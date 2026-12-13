//! QIDIStudio importer metadata compatibility applied automatically only
//! to QIDI conversion outputs. Normalizes simple prefixed core markup and Application metadata.
use quick_xml::events::Event;
use quick_xml::Reader;

#[cfg(test)]
const QIDI_APPLICATION: &[u8] = b"<metadata name=\"Application\">QIDIStudio-01.09.03.51</metadata>";

// Some native importers require the core model tags in the default
// namespace. Normalize only the proven, unambiguous case: a model whose
// elements all use a single root-bound core prefix, with no nested namespace
// declarations. Keep the prefix binding for attributes/QName references.
// Complex namespace layouts retain their original tags.
fn default_core_namespace(raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    use quick_xml::{events::BytesEnd, Writer};
    const CORE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
    let mut reader = Reader::from_reader(raw);
    let mut writer = Writer::new(Vec::new());
    let mut prefix: Option<String> = None;
    loop {
        let mut event = reader
            .read_event()
            .map_err(|e| format!("QIDI model XML: {e}"))?;
        match &mut event {
            Event::Start(tag) | Event::Empty(tag) => {
                let name = tag.name().as_ref().to_owned();
                if prefix.is_none() {
                    let Some(colon) = name.find(':') else {
                        return Ok(None);
                    };
                    if &name[colon + 1..] != "model" {
                        return Ok(None);
                    }
                    let binding = format!("xmlns:{}", &name[..colon]);
                    let mut core_bound = false;
                    for attr in tag.attributes() {
                        let attr = attr.map_err(|e| format!("3MF attribute: {e}"))?;
                        if attr.key.as_ref() == "xmlns" {
                            return Ok(None);
                        }
                        if attr.key.as_ref() == binding {
                            core_bound = attr.value.as_ref() == CORE;
                        }
                    }
                    if !core_bound {
                        return Ok(None);
                    }
                    prefix = Some(name[..=colon].to_owned());
                    tag.push_attribute(("xmlns", CORE));
                } else {
                    for attr in tag.attributes() {
                        let attr = attr.map_err(|e| format!("3MF attribute: {e}"))?;
                        if attr.key.as_ref() == "xmlns" || attr.key.as_ref().starts_with("xmlns:") {
                            return Ok(None);
                        }
                    }
                }
                let p = prefix.as_deref().unwrap();
                if !name.starts_with(p) {
                    return Ok(None);
                }
                tag.set_name(&name[p.len()..]);
            }
            Event::End(tag) => {
                let Some(p) = prefix.as_deref() else {
                    return Ok(None);
                };
                let name = tag.name();
                let Some(local) = name.as_ref().strip_prefix(p) else {
                    return Ok(None);
                };
                *tag = BytesEnd::new(local).into_owned();
            }
            Event::Eof => break,
            Event::DocType(_) => return Err("3MF model XML DOCTYPE is not permitted".into()),
            _ => {}
        }
        writer
            .write_event(event)
            .map_err(|e| format!("QIDI model XML output: {e}"))?;
    }
    Ok(prefix.map(|_| writer.into_inner()))
}

pub(crate) fn set_qidi_application_metadata(raw: &[u8]) -> Result<Vec<u8>, String> {
    set_application_metadata(raw, "QIDIStudio-01.09.03.51", true)
}

// This is a format compatibility marker, not a claim that ElegooSlicer
// authored the file. v1.5.3.5's importer checks the first version number
// in an ElegooSlicer-prefixed Application tag. Exact native export and
// strict re-open tests established this CC2 dialect.
pub(crate) fn set_elegoo_cc2_application_metadata(raw: &[u8]) -> Result<Vec<u8>, String> {
    set_application_metadata(
        raw,
        "ElegooSlicer-1.5.3.5-compatible (SliceCraft conversion)",
        false,
    )
}

fn set_application_metadata(
    raw: &[u8],
    application: &str,
    normalize_qidi: bool,
) -> Result<Vec<u8>, String> {
    let normalized = if normalize_qidi {
        default_core_namespace(raw)?
    } else {
        None
    };
    let raw = normalized.as_deref().unwrap_or(raw);
    let mut metadata_name = "metadata".to_owned();
    let mut reader = Reader::from_reader(raw);
    let mut depth = 0usize;
    let mut root_end: Option<usize> = None;
    let mut app_start: Option<usize> = None;
    let mut app_end: Option<usize> = None;
    let mut opened_app: Option<usize> = None;
    loop {
        let before = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|e| format!("QIDI model XML: {e}"))?;
        let after = reader.buffer_position() as usize;
        match event {
            Event::Start(start) => {
                if depth == 0 {
                    if start.local_name().as_ref() != "model" || root_end.is_some() {
                        return Err("QIDI 3MF has no single model XML root".into());
                    }
                    root_end = Some(after);
                    let name = start.name();
                    if let Some(colon) = name.as_ref().find(':') {
                        metadata_name = name.as_ref()[..=colon].to_owned();
                        metadata_name.push_str("metadata");
                    }
                } else if depth == 1 && start.name().as_ref() == metadata_name {
                    for attribute in start.attributes() {
                        let attribute = attribute.map_err(|e| format!("3MF attribute: {e}"))?;
                        if attribute.key.local_name().as_ref() == "name"
                            && attribute.value.as_ref() == "Application"
                        {
                            if app_start.is_some() || opened_app.is_some() {
                                return Err("duplicate 3MF Application metadata".into());
                            }
                            opened_app = Some(before);
                        }
                    }
                }
                depth += 1;
            }
            Event::Empty(start) => {
                if depth == 1 && start.name().as_ref() == metadata_name {
                    for attribute in start.attributes() {
                        let attribute = attribute.map_err(|e| format!("3MF attribute: {e}"))?;
                        if attribute.key.local_name().as_ref() == "name"
                            && attribute.value.as_ref() == "Application"
                        {
                            if app_start.is_some() || opened_app.is_some() {
                                return Err("duplicate 3MF Application metadata".into());
                            }
                            app_start = Some(before);
                            app_end = Some(after);
                        }
                    }
                }
            }
            Event::End(end) => {
                if depth == 0 {
                    return Err("unexpected 3MF model XML end tag".into());
                }
                if depth == 2 && end.name().as_ref() == metadata_name {
                    if let Some(first) = opened_app.take() {
                        app_start = Some(first);
                        app_end = Some(after);
                    }
                }
                depth -= 1;
            }
            Event::DocType(_) => return Err("3MF model XML DOCTYPE is not permitted".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    let root_end = root_end.ok_or_else(|| "missing 3MF model root".to_owned())?;
    if depth != 0 || opened_app.is_some() {
        return Err("incomplete QIDI 3MF model XML".into());
    }
    let (from, to) = match (app_start, app_end) {
        (Some(from), Some(to)) => (from, to),
        (None, None) => (root_end, root_end),
        _ => return Err("incomplete 3MF Application metadata".into()),
    };
    let mut result = Vec::with_capacity(raw.len() + application.len() + 40);
    result.extend_from_slice(&raw[..from]);
    if from == to {
        result.extend_from_slice(b"\n  ");
    }
    result.extend_from_slice(b"<");
    result.extend_from_slice(metadata_name.as_bytes());
    result.extend_from_slice(b" name=\"Application\">");
    result.extend_from_slice(application.as_bytes());
    result.extend_from_slice(b"</");
    result.extend_from_slice(metadata_name.as_bytes());
    result.extend_from_slice(b">");
    result.extend_from_slice(&raw[to..]);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adds_and_replaces_only_model_application() {
        let source = b"<?xml version='1.0'?><model xmlns='urn:3mf'><resources/><build/></model>";
        let converted = set_qidi_application_metadata(source).unwrap();
        assert_eq!(
            converted.iter().filter(|b| **b == b'<').count(),
            source.iter().filter(|b| **b == b'<').count() + 2
        );
        assert!(converted
            .windows(QIDI_APPLICATION.len())
            .any(|w| w == QIDI_APPLICATION));
        assert_eq!(
            set_qidi_application_metadata(&converted).unwrap(),
            converted
        );
        let old = b"<model><metadata name='Application'>BambuStudio-1.0</metadata><build/></model>";
        let changed = set_qidi_application_metadata(old).unwrap();
        assert!(!changed
            .windows(b"BambuStudio".len())
            .any(|w| w == b"BambuStudio"));
        assert_eq!(set_qidi_application_metadata(&changed).unwrap(), changed);
        assert!(set_qidi_application_metadata(b"<model><metadata name='Application'>A</metadata><metadata name='Application'>B</metadata></model>").is_err());
    }

    #[test]
    fn elegoo_cc2_marker_identifies_conversion_and_preserves_payload() {
        let source = br#"<model xmlns="urn:3mf"><metadata name="Application">BambuStudio-01.10.01.50</metadata><metadata name="Designer">Artist</metadata><resources/><build/></model>"#;
        let result = set_elegoo_cc2_application_metadata(source).unwrap();
        let expected = br#"<model xmlns="urn:3mf"><metadata name="Application">ElegooSlicer-1.5.3.5-compatible (SliceCraft conversion)</metadata><metadata name="Designer">Artist</metadata><resources/><build/></model>"#;
        assert_eq!(result, expected);
        assert_eq!(
            set_elegoo_cc2_application_metadata(&result).unwrap(),
            result
        );
        assert!(set_elegoo_cc2_application_metadata(b"<model><metadata name='Application'>A</metadata><metadata name='Application'>B</metadata></model>").is_err());
    }

    #[test]
    fn prefixed_core_model_uses_default_namespace_without_touching_payload() {
        let xml = br#"<c:model xmlns:c="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="urn:paint"><c:metadata name="Application">Old</c:metadata><c:resources><c:triangle v1="0" v2="2" v3="1" p:paint="4"/></c:resources><c:build/></c:model>"#;
        let result = set_qidi_application_metadata(xml).unwrap();
        let s = std::str::from_utf8(&result).unwrap();
        assert!(s.starts_with("<model "));
        assert!(s.contains("xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\""));
        assert!(s.contains("<triangle v1=\"0\" v2=\"2\" v3=\"1\" p:paint=\"4\"/>"));
        assert!(s.contains("<metadata name=\"Application\">QIDIStudio-01.09.03.51</metadata>"));
        assert!(!s.contains("<c:"));
        assert_eq!(set_qidi_application_metadata(&result).unwrap(), result);
    }

    #[test]
    fn complex_prefixed_model_retains_namespace_layout_and_qualifies_metadata() {
        let xml = br#"<c:model xmlns:c="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><c:resources xmlns:p="urn:paint"><p:extra/></c:resources><c:build/></c:model>"#;
        let result = set_qidi_application_metadata(xml).unwrap();
        let s = std::str::from_utf8(&result).unwrap();
        assert!(s.starts_with("<c:model "));
        assert!(s.contains("<c:metadata name=\"Application\">QIDIStudio-01.09.03.51</c:metadata>"));
        assert!(s.contains("<c:resources xmlns:p=\"urn:paint\"><p:extra/></c:resources>"));
        assert_eq!(set_qidi_application_metadata(&result).unwrap(), result);
    }
}
