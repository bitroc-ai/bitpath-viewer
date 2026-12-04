//! Recover legacy Explicit VR Little Endian files whose short-form VR bytes
//! were zeroed, while leaving the source and its pixel stream intact.
use super::EXPLICIT_LE;
use crate::i18n::Text;
use dicom_core::{
    Tag,
    dictionary::{DataDictionary, DataDictionaryEntry},
    header::VR,
};
use dicom_dictionary_std::{StandardDataDictionary, tags};
use dicom_object::FileMetaTable;
use std::{
    io::{self, BufReader, Read, Seek, SeekFrom},
    ops::Range,
};

const HEADER_LIMIT: u64 = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_REPAIRS: usize = 256;
const ITEM: Tag = Tag(0xfffe, 0xe000);
const ITEM_END: Tag = Tag(0xfffe, 0xe00d);
const SEQUENCE_END: Tag = Tag(0xfffe, 0xe0dd);

struct Edit {
    range: Range<usize>,
    bytes: Vec<u8>,
}

pub(super) fn repair_prefix<R: Read + Seek>(
    input: &mut BufReader<R>,
    magic_at: u64,
) -> io::Result<Option<Vec<u8>>> {
    let mut zeroed_vr = false;
    match scan(input, magic_at, &mut zeroed_vr) {
        Ok(repaired @ Some(_)) => Ok(repaired),
        Err(error) if zeroed_vr => Err(error),
        Ok(None) if zeroed_vr => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            Text::pair(
                "无法确认异常字段的长度或像素边界",
                "Couldn’t determine where the damaged field or pixel data ends",
            ),
        )),
        _ => Ok(None),
    }
}

fn scan<R: Read + Seek>(
    input: &mut BufReader<R>,
    magic_at: u64,
    zeroed_vr: &mut bool,
) -> io::Result<Option<Vec<u8>>> {
    input.seek(SeekFrom::Start(magic_at))?;
    let Ok(meta) = FileMetaTable::from_reader((&mut *input).take(HEADER_LIMIT - magic_at)) else {
        return Ok(None);
    };
    if meta.transfer_syntax() != EXPLICIT_LE {
        return Ok(None);
    }
    let dataset_start = input.stream_position()?;
    let file_length = input.seek(SeekFrom::End(0))?;
    input.seek(SeekFrom::Start(dataset_start))?;

    let mut edits = Vec::new();
    let mut scopes = Vec::new();
    let mut group_length = None;
    let mut current_group = None;
    let pixel_at = loop {
        let at = input.stream_position()?;
        if at >= HEADER_LIMIT {
            return Ok(None);
        }
        let mut head = [0; 8];
        input.read_exact(&mut head)?;
        let tag = Tag(u16_at(&head[..2]), u16_at(&head[2..4]));
        let position = at as usize;

        if tag.0 == 0xfffe {
            let length = u32_at(&head[4..]);
            match (tag, scopes.last().copied(), length) {
                (ITEM, Some(SEQUENCE_END), u32::MAX) => {
                    scopes.push(ITEM_END);
                }
                (ITEM, Some(SEQUENCE_END), length) => {
                    if !skip(input, length, file_length)? {
                        return Ok(None);
                    }
                }
                (tag, Some(end), 0) if tag == end => {
                    scopes.pop();
                }
                _ => return Ok(None),
            }
            continue;
        }

        if scopes.last() == Some(&SEQUENCE_END) {
            return Ok(None);
        }
        let top = scopes.is_empty();
        if top && current_group != Some(tag.0) {
            finish_group(&mut group_length, &mut edits);
            current_group = Some(tag.0);
        }
        let vr_bytes = [head[4], head[5]];
        let length = if let Some(vr) = VR::from_binary(vr_bytes) {
            if long_vr(vr) {
                let mut length_bytes = [0; 4];
                input.read_exact(&mut length_bytes)?;
                u32_at(&length_bytes)
            } else {
                u32::from(u16_at(&head[6..]))
            }
        } else if vr_bytes == [0, 0] {
            *zeroed_vr = true;
            if !top || tag.0 <= 2 || edits.len() >= MAX_REPAIRS {
                return Ok(None);
            }
            let length = u32::from(u16_at(&head[6..]));
            if tag.0 % 2 == 1 && tag.1 >= 0x1000 {
                // Preserve an unknown private value as opaque bytes. UN uses
                // the long header, so account for its extra four bytes.
                let mut bytes = b"UN\0\0".to_vec();
                bytes.extend(length.to_le_bytes());
                edits.push(Edit {
                    range: position + 4..position + 8,
                    bytes,
                });
                if let Some((_, _, extra)) = &mut group_length {
                    *extra += 4;
                }
            } else {
                let Some(vr) = StandardDataDictionary
                    .by_tag(tag)
                    .and_then(|entry| entry.vr().exact())
                    .filter(|vr| !long_vr(*vr))
                else {
                    return Ok(None);
                };
                edits.push(Edit {
                    range: position + 4..position + 6,
                    bytes: vr.to_bytes().to_vec(),
                });
            }
            length
        } else {
            return Ok(None);
        };

        if top && tag == tags::PIXEL_DATA {
            // This fallback is for native pixels. Confirm we reached a valid
            // pixel boundary through element headers, never through a byte search.
            if edits.is_empty()
                || !length.is_multiple_of(2)
                || !matches!(&vr_bytes, b"OB" | b"OW")
                || length == 0
                || length == u32::MAX
                || input.stream_position()? + u64::from(length) > file_length
            {
                return Ok(None);
            }
            break at;
        }
        if top && tag.1 == 0 && vr_bytes == *b"UL" && length == 4 {
            let mut value = [0; 4];
            input.read_exact(&mut value)?;
            group_length = Some((position + 8, u32_at(&value), 0));
            continue;
        }
        if length == u32::MAX {
            if !matches!(&vr_bytes, b"SQ" | b"UN") || scopes.len() >= MAX_DEPTH {
                return Ok(None);
            }
            scopes.push(SEQUENCE_END);
        } else if !skip(input, length, file_length)? {
            return Ok(None);
        }
    };

    input.rewind()?;
    let mut prefix = vec![0; pixel_at as usize];
    input.read_exact(&mut prefix)?;
    edits.sort_unstable_by_key(|edit| edit.range.start);
    for edit in edits.into_iter().rev() {
        prefix.splice(edit.range, edit.bytes);
    }
    Ok(Some(prefix))
}

fn skip<R: Read + Seek>(
    input: &mut BufReader<R>,
    length: u32,
    file_length: u64,
) -> io::Result<bool> {
    let end = input.stream_position()? + u64::from(length);
    if !length.is_multiple_of(2) || end > file_length || end > HEADER_LIMIT {
        return Ok(false);
    }
    input.seek_relative(i64::from(length))?;
    Ok(true)
}

fn finish_group(group: &mut Option<(usize, u32, u32)>, edits: &mut Vec<Edit>) {
    if let Some((at, length, extra)) = group.take()
        && extra != 0
        && let Some(length) = length.checked_add(extra)
    {
        edits.push(Edit {
            range: at..at + 4,
            bytes: length.to_le_bytes().to_vec(),
        });
    }
}

fn long_vr(vr: VR) -> bool {
    matches!(
        vr,
        VR::OB
            | VR::OD
            | VR::OF
            | VR::OL
            | VR::OV
            | VR::OW
            | VR::SQ
            | VR::SV
            | VR::UC
            | VR::UN
            | VR::UR
            | VR::UT
            | VR::UV
    )
}

fn u16_at(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().unwrap())
}

fn u32_at(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}
