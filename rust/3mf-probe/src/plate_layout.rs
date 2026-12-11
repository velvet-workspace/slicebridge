//! Preserve plate-local coordinates when retargeting verified Bambu/QIDI/Snapmaker
//! Orca-family plate grid. Mesh and assembly-view transforms stay untouched.
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

type Instance = (u32, u32);
type Delta = (f64, f64);

#[derive(Default)]
struct Plate {
    id: Option<usize>,
    instances: Vec<Instance>,
}

fn attribute(tag: &BytesStart<'_>, name: &[u8]) -> Result<Option<String>, String> {
    for attr in tag.attributes() {
        let attr = attr.map_err(|e| format!("plate layout attribute: {e}"))?;
        if attr.key.as_ref().as_bytes() == name {
            return Ok(Some(attr.value.as_ref().to_owned()));
        }
    }
    Ok(None)
}

fn plates(xml: &[u8]) -> Result<Vec<Plate>, String> {
    let mut reader = Reader::from_reader(xml);
    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut result: Vec<Plate> = Vec::new();
    let mut instance: (Option<u32>, Option<u32>) = (None, None);
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("plate layout XML: {e}"))?;
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                let local = tag.local_name();
                let name = local.as_ref().as_bytes();
                let in_plate = stack.len() == 2 && stack[0] == b"config" && stack[1] == b"plate";
                let in_instance = stack.len() == 3
                    && stack[0] == b"config"
                    && stack[1] == b"plate"
                    && stack[2] == b"model_instance";
                if name == b"plate" && stack.len() == 1 && stack[0] == b"config" {
                    result.push(Plate::default());
                } else if name == b"model_instance" && in_plate {
                    instance = (None, None);
                } else if name == b"metadata" && (in_plate || in_instance) {
                    let key = attribute(tag, b"key")?.unwrap_or_default();
                    let value = attribute(tag, b"value")?.unwrap_or_default();
                    if in_plate && key == "plater_id" {
                        let plate = result.last_mut().ok_or("missing plate")?;
                        if plate
                            .id
                            .replace(value.parse::<usize>().map_err(|_| "invalid plater_id")?)
                            .is_some()
                        {
                            return Err("duplicate plater_id".into());
                        }
                    } else if in_instance && (key == "object_id" || key == "instance_id") {
                        let field = if key == "object_id" {
                            &mut instance.0
                        } else {
                            &mut instance.1
                        };
                        if field
                            .replace(
                                value
                                    .parse::<u32>()
                                    .map_err(|_| "invalid plate instance id")?,
                            )
                            .is_some()
                        {
                            return Err("duplicate plate instance id".into());
                        }
                    }
                }
                if matches!(event, Event::Start(_)) {
                    stack.push(name.to_vec());
                }
            }
            Event::End(tag) => {
                if stack.len() == 3
                    && stack[0] == b"config"
                    && stack[1] == b"plate"
                    && tag.local_name().as_ref() == "model_instance"
                {
                    result.last_mut().ok_or("missing plate")?.instances.push((
                        instance.0.take().ok_or("missing object_id")?,
                        instance.1.take().ok_or("missing instance_id")?,
                    ));
                }
                stack.pop();
            }
            Event::DocType(_) => return Err("plate layout XML DOCTYPE is not permitted".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(result)
}

fn bed_size(area: Option<&Value>) -> Result<(f64, f64), String> {
    let points = area
        .and_then(Value::as_array)
        .filter(|p| p.len() >= 3)
        .ok_or("multi-plate layout requires printable_area points")?;
    let mut min = (f64::INFINITY, f64::INFINITY);
    let mut max = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in points {
        let (x, y) = p
            .as_str()
            .and_then(|s| s.split_once('x'))
            .ok_or("invalid printable_area point")?;
        let x = x.parse::<f64>().map_err(|_| "invalid printable_area x")?;
        let y = y.parse::<f64>().map_err(|_| "invalid printable_area y")?;
        if !x.is_finite() || !y.is_finite() {
            return Err("non-finite printable_area coordinate".into());
        }
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    let size = (max.0 - min.0, max.1 - min.1);
    if !size.0.is_finite() || !size.1.is_finite() || size.0 <= 0.0 || size.1 <= 0.0 {
        return Err("invalid printable_area size".into());
    }
    Ok(size)
}

// Both verified native implementations use ceil(sqrt(count)) columns and a
// 20% gap on each respective bed dimension, with rows in negative Y.
// BambuStudio v01.10.01.50 PartPlate.cpp:3125,3874,3882 and PartPlate.hpp:37;
// QIDIStudio v2.07.02.73 PartPlate.cpp:4268,5167,5175 and PartPlate.hpp:38.
// Snapmaker Orca v2.4.2 PartPlate.cpp: plate grid stride verified on the real U1 project.
fn plate_delta(index: usize, columns: usize, source: (f64, f64), target: (f64, f64)) -> Delta {
    (
        (index % columns) as f64 * 1.2 * (target.0 - source.0),
        -((index / columns) as f64) * 1.2 * (target.1 - source.1),
    )
}

pub(crate) struct Rebase {
    remaining: BTreeMap<Instance, Delta>,
    occurrences: BTreeMap<u32, u32>,
}

impl Rebase {
    // The grid law is shared; enable it only for the observed source/target
    // family pairing until another slicer's layout has been verified.
    pub(crate) fn applicable(source: &Map<String, Value>, target: &Value) -> bool {
        source
            .get("printer_model")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("Bambu Lab "))
            && matches!(
                target.get("printer_model").and_then(Value::as_str),
                Some("X-Plus 5" | "Snapmaker U1")
            )
    }

    pub(crate) fn new(
        xml: &[u8],
        source: &Map<String, Value>,
        target: &Value,
    ) -> Result<Option<Self>, String> {
        let plates = plates(xml)?;
        if plates.len() < 2 {
            return Ok(None);
        }
        let source_size = bed_size(source.get("printable_area"))?;
        let target_size = bed_size(target.get("printable_area"))?;
        if source_size == target_size {
            return Ok(None);
        }
        let cols = (plates.len() as f64).sqrt().ceil() as usize;
        let mut remaining = BTreeMap::new();
        for (index, plate) in plates.into_iter().enumerate() {
            if plate.id != Some(index + 1) {
                return Err("plate layout requires consecutive ordered plater_id values".into());
            }
            let delta = plate_delta(index, cols, source_size, target_size);
            for item in plate.instances {
                if remaining.insert(item, delta).is_some() {
                    return Err("model instance assigned to multiple plates".into());
                }
            }
        }
        if remaining.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            remaining,
            occurrences: BTreeMap::new(),
        }))
    }

    pub(crate) fn rewrite_item(
        &mut self,
        item: &BytesStart<'_>,
    ) -> Result<BytesStart<'static>, String> {
        let id = attribute(item, b"objectid")?
            .ok_or("build item missing objectid")?
            .parse::<u32>()
            .map_err(|_| "invalid build objectid")?;
        let instance = self.occurrences.entry(id).or_default();
        let key = (id, *instance);
        *instance = instance.checked_add(1).ok_or("too many object instances")?;
        let (dx, dy) = self
            .remaining
            .remove(&key)
            .ok_or("build item has no explicit plate membership")?;
        if dx == 0.0 && dy == 0.0 {
            return Ok(item.to_owned().into_owned());
        }
        let transform =
            attribute(item, b"transform")?.ok_or("plate build item missing transform")?;
        let mut parts: Vec<String> = transform.split_whitespace().map(str::to_owned).collect();
        if parts.len() != 12 {
            return Err("plate build item transform must have 12 values".into());
        }
        let values: Vec<f64> = parts
            .iter()
            .map(|s| s.parse::<f64>().map_err(|_| "invalid build transform"))
            .collect::<Result<_, _>>()?;
        if values.iter().any(|v| !v.is_finite())
            || !(values[9] + dx).is_finite()
            || !(values[10] + dy).is_finite()
        {
            return Err("non-finite build transform".into());
        }
        if dx != 0.0 {
            parts[9] = (values[9] + dx).to_string();
        }
        if dy != 0.0 {
            parts[10] = (values[10] + dy).to_string();
        }
        let new_transform = parts.join(" ");
        let mut updated = item.to_owned();
        updated.clear_attributes();
        for attr in item.attributes() {
            let attr = attr.map_err(|e| format!("build item attribute: {e}"))?;
            if attr.key.as_ref() == "transform" {
                updated.push_attribute(("transform", new_transform.as_str()));
            } else {
                updated.push_attribute(attr);
            }
        }
        Ok(updated.into_owned())
    }

    pub(crate) fn finish(&self) -> Result<(), String> {
        if self.remaining.is_empty() {
            Ok(())
        } else {
            Err("plate membership refers to absent build item".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    fn xml() -> &'static [u8] {
        br#"<config><plate><metadata key="plater_id" value="1"/><model_instance><metadata key="object_id" value="2"/><metadata key="instance_id" value="0"/></model_instance></plate><plate><metadata key="plater_id" value="2"/><model_instance><metadata key="object_id" value="4"/><metadata key="instance_id" value="0"/></model_instance></plate></config>"#
    }

    #[test]
    fn real_two_plate_geometry_preserves_plate_local_position() {
        let source = json!({"printer_model":"Bambu Lab P1S","printable_area":["0x0","256x0","256x256","0x256"]});
        let target = json!({"printer_model":"X-Plus 5","printable_area":["0x0","320x0","320x320","0x320","0x0"]});
        let source = source.as_object().unwrap();
        assert!(Rebase::applicable(source, &target));
        let mut layout = Rebase::new(xml(), source, &target).unwrap().unwrap();
        let input = br#"<model><resources><object id="2"><mesh><vertices><vertex x="1" y="2" z="3"/></vertices></mesh></object></resources><build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 125.976005 124.10616 17.5"/><item objectid="4" transform="0 1 0 -1 0 0 0 0 1 429.222549 134.027286 2.5" printable="1"/></build></model>"#;
        let mut out = Vec::new();
        crate::paint::rewrite_model_paint_stream_with_layout(
            Cursor::new(input),
            &mut out,
            &BTreeMap::new(),
            Some(&mut layout),
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains(r#"vertex x="1" y="2" z="3""#));
        assert!(out.contains(r#"transform="1 0 0 0 1 0 0 0 1 125.976005 124.10616 17.5""#));
        let mut r = Reader::from_str(&out);
        loop {
            match r.read_event().unwrap() {
                Event::Empty(tag)
                    if attribute(&tag, b"objectid").unwrap().as_deref() == Some("4") =>
                {
                    let transform = attribute(&tag, b"transform").unwrap().unwrap();
                    let t: Vec<f64> = transform
                        .split_whitespace()
                        .map(|s| s.parse().unwrap())
                        .collect();
                    assert_eq!(&t[..9], &[0., 1., 0., -1., 0., 0., 0., 0., 1.]);
                    assert!((t[9] - 384.0 - (429.222549 - 307.2)).abs() < 1e-8);
                    assert_eq!(&t[10..], &[134.027286, 2.5]);
                    assert_eq!(attribute(&tag, b"printable").unwrap().as_deref(), Some("1"));
                    break;
                }
                Event::Eof => panic!("missing second item"),
                _ => {}
            }
        }
    }

    #[test]
    fn snapmaker_u1_real_plate_local_position() {
        let source = json!({"printer_model":"Bambu Lab P1S","printable_area":["0x0","256x0","256x256","0x256"]});
        let target = json!({"printer_model":"Snapmaker U1","printable_area":["0.5x1","270.5x1","270.5x271","0.5x271"]});
        let source = source.as_object().unwrap();
        assert!(Rebase::applicable(source, &target));
        let mut unknown = target.clone();
        unknown["printer_model"] = json!("Unverified printer");
        assert!(!Rebase::applicable(source, &unknown));
        let mut layout = Rebase::new(xml(), source, &target).unwrap().unwrap();
        let first = BytesStart::from_content(
            "item objectid=\"2\" transform=\"1 0 0 0 1 0 0 0 1 125.976005 124.10616 17.5\"",
            4,
        );
        let second = BytesStart::from_content(
            "item objectid=\"4\" transform=\"1 0 0 0 1 0 0 0 1 429.222549 134.027286 2.5\"",
            4,
        );
        assert_eq!(
            layout.rewrite_item(&first).unwrap().as_ref(),
            first.as_ref()
        );
        let updated = layout.rewrite_item(&second).unwrap();
        let t: Vec<f64> = attribute(&updated, b"transform")
            .unwrap()
            .unwrap()
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        assert!((t[9] - 324.0 - (429.222549 - 307.2)).abs() < 1e-8);
        assert_eq!(&t[10..], &[134.027286, 2.5]);
        layout.finish().unwrap();
    }

    #[test]
    fn repeated_object_occurrences_across_three_plates() {
        let source = json!({"printer_model":"Bambu Lab P1S","printable_area":["0x0","256x0","256x256","0x256"]});
        let target =
            json!({"printer_model":"X-Plus 5","printable_area":["0x0","320x0","320x320","0x320"]});
        // Plate membership order intentionally differs from build order.
        let membership = br#"<config>
          <plate><metadata key="plater_id" value="1"/><model_instance><metadata key="object_id" value="7"/><metadata key="instance_id" value="1"/></model_instance></plate>
          <plate><metadata key="plater_id" value="2"/><model_instance><metadata key="object_id" value="9"/><metadata key="instance_id" value="0"/></model_instance><model_instance><metadata key="object_id" value="7"/><metadata key="instance_id" value="0"/></model_instance></plate>
          <plate><metadata key="plater_id" value="3"/><model_instance><metadata key="object_id" value="7"/><metadata key="instance_id" value="2"/></model_instance></plate>
        </config>"#;
        let input = br#"<model><resources><object id="7"><mesh><vertices><vertex x="1" y="2" z="3"/></vertices></mesh></object></resources><build>
          <item objectid="7" transform="0 1 0 -1 0 0 0 0 1 317.2 20 3" printable="1"/>
          <item objectid="9" transform="1 0 0 0 1 0 0 0 1 337.2 40 4"/>
          <item objectid="7" transform="1 0 0 0 1 0 0 0 1 50 60 5"/>
          <item objectid="7" transform="1 0 0 0 1 0 0 0 1 70 -227.2 6"/>
        </build></model>"#;
        let mut layout = Rebase::new(membership, source.as_object().unwrap(), &target)
            .unwrap()
            .unwrap();
        let mut out = Vec::new();
        crate::paint::rewrite_model_paint_stream_with_layout(
            Cursor::new(input),
            &mut out,
            &BTreeMap::new(),
            Some(&mut layout),
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains(r#"vertex x="1" y="2" z="3""#));
        let mut reader = Reader::from_str(&out);
        let mut items = Vec::new();
        loop {
            match reader.read_event().unwrap() {
                Event::Empty(tag) if tag.local_name().as_ref() == "item" => {
                    let id = attribute(&tag, b"objectid").unwrap().unwrap();
                    let t: Vec<f64> = attribute(&tag, b"transform")
                        .unwrap()
                        .unwrap()
                        .split_whitespace()
                        .map(|v| v.parse().unwrap())
                        .collect();
                    items.push((id, t));
                }
                Event::Eof => break,
                _ => {}
            }
        }
        assert_eq!(items.len(), 4);
        let expected = [
            ("7", 394., 20., 3.),
            ("9", 414., 40., 4.),
            ("7", 50., 60., 5.),
            ("7", 70., -304., 6.),
        ];
        for ((id, t), (eid, x, y, z)) in items.iter().zip(expected) {
            assert_eq!(id, eid);
            assert!(
                (t[9] - x).abs() < 1e-8 && (t[10] - y).abs() < 1e-8 && (t[11] - z).abs() < 1e-8
            );
        }
        assert_eq!(&items[0].1[..9], &[0., 1., 0., -1., 0., 0., 0., 0., 1.]);
        layout.finish().unwrap();
        // A fifth occurrence has no membership and must fail rather than guess.
        let extra = BytesStart::from_content("item objectid=\"7\"", 4);
        assert!(layout.rewrite_item(&extra).is_err());
    }

    #[test]
    fn next_row_changes_y_and_not_x() {
        let d = plate_delta(2, 2, (256., 256.), (320., 300.));
        assert_eq!(d.0, 0.);
        assert!((d.1 + 52.8).abs() < 1e-9);
    }

    #[test]
    fn invalid_membership_and_same_bed() {
        let source = json!({"printer_model":"Bambu Lab P1S","printable_area":["0x0","256x0","256x256","0x256"]});
        let target =
            json!({"printer_model":"X-Plus 5","printable_area":["0x0","320x0","320x320","0x320"]});
        let mut same = target.clone();
        same["printable_area"] = source["printable_area"].clone();
        assert!(Rebase::new(xml(), source.as_object().unwrap(), &same)
            .unwrap()
            .is_none());
        let mut layout = Rebase::new(xml(), source.as_object().unwrap(), &target)
            .unwrap()
            .unwrap();
        let tag = BytesStart::from_content("item objectid=\"99\"", 4);
        assert!(layout.rewrite_item(&tag).is_err());
        assert!(layout.finish().is_err());
    }
}
