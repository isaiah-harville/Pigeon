//! Compact, lossless encoding of the JSON values OpenMLS's memory storage
//! keeps.
//!
//! `openmls_memory_storage` serializes every value with `serde_json`, so each
//! byte of a key, secret, or tree node becomes a decimal number and a comma:
//! about 3.6 stored bytes per byte. This codec stores the same JSON value with
//! one tag byte per node and packs every array whose elements are all integers
//! in `0..=255` as raw bytes. Decoding rebuilds an equal `serde_json::Value`, so
//! OpenMLS reads back exactly what it wrote. The encoded length depends only on
//! the value's shape, never on the bytes inside a packed array.
//!
//! Format, all lengths and counts big-endian `u32`:
//!
//! | Tag | Value | Body |
//! | --- | --- | --- |
//! | 0 | null | none |
//! | 1, 2 | false, true | none |
//! | 3 | integer `0..=u64::MAX` | 8 bytes |
//! | 4 | negative integer | 8 bytes, two's complement |
//! | 5 | float | 8 bytes, IEEE 754 |
//! | 6 | string | length, UTF-8 |
//! | 7 | array | count, elements |
//! | 8 | array of integers `0..=255` | length, raw bytes |
//! | 9 | object | count, then (string length, UTF-8 key, value) per entry |

use serde_json::{Map, Number, Value};

use crate::Error;

const MAX_DEPTH: usize = 64;

pub(super) fn encode_json(json: &[u8], output: &mut Vec<u8>) -> Result<(), Error> {
    let value: Value = serde_json::from_slice(json).map_err(Error::StateJson)?;
    encode_value(&value, output)
}

pub(super) fn decode_json(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut reader = Reader { bytes, position: 0 };
    let value = reader.value(0)?;
    if reader.position != bytes.len() {
        return Err(Error::Serialization);
    }
    serde_json::to_vec(&value).map_err(|_| Error::Serialization)
}

fn encode_value(value: &Value, output: &mut Vec<u8>) -> Result<(), Error> {
    match value {
        Value::Null => output.push(0),
        Value::Bool(false) => output.push(1),
        Value::Bool(true) => output.push(2),
        Value::Number(number) => {
            if let Some(unsigned) = number.as_u64() {
                output.push(3);
                output.extend_from_slice(&unsigned.to_be_bytes());
            } else if let Some(signed) = number.as_i64() {
                output.push(4);
                output.extend_from_slice(&signed.to_be_bytes());
            } else {
                let float = number.as_f64().ok_or(Error::Serialization)?;
                output.push(5);
                output.extend_from_slice(&float.to_be_bytes());
            }
        }
        Value::String(string) => {
            output.push(6);
            write_bytes(output, string.as_bytes())?;
        }
        Value::Array(items) => {
            if let Some(packed) = packed_bytes(items) {
                output.push(8);
                write_bytes(output, &packed)?;
            } else {
                output.push(7);
                write_length(output, items.len())?;
                for item in items {
                    encode_value(item, output)?;
                }
            }
        }
        Value::Object(entries) => {
            output.push(9);
            write_length(output, entries.len())?;
            for (key, item) in entries {
                write_bytes(output, key.as_bytes())?;
                encode_value(item, output)?;
            }
        }
    }
    Ok(())
}

fn packed_bytes(items: &[Value]) -> Option<Vec<u8>> {
    items
        .iter()
        .map(|item| item.as_u64().and_then(|number| u8::try_from(number).ok()))
        .collect()
}

pub(super) fn write_length(output: &mut Vec<u8>, length: usize) -> Result<(), Error> {
    let length = u32::try_from(length).map_err(|_| Error::Serialization)?;
    output.extend_from_slice(&length.to_be_bytes());
    Ok(())
}

pub(super) fn write_bytes(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
    write_length(output, bytes.len())?;
    output.extend_from_slice(bytes);
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let end = self
            .position
            .checked_add(length)
            .ok_or(Error::Serialization)?;
        let slice = self
            .bytes
            .get(self.position..end)
            .ok_or(Error::Serialization)?;
        self.position = end;
        Ok(slice)
    }

    fn eight(&mut self) -> Result<[u8; 8], Error> {
        self.take(8)?.try_into().map_err(|_| Error::Serialization)
    }

    fn length(&mut self) -> Result<usize, Error> {
        let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| Error::Serialization)?;
        Ok(u32::from_be_bytes(bytes) as usize)
    }

    /// A count of elements, each at least one byte, so a corrupt count cannot
    /// reserve more than the input could hold.
    fn count(&mut self) -> Result<usize, Error> {
        let count = self.length()?;
        if count > self.bytes.len() - self.position {
            return Err(Error::Serialization);
        }
        Ok(count)
    }

    fn string(&mut self) -> Result<String, Error> {
        let length = self.length()?;
        String::from_utf8(self.take(length)?.to_vec()).map_err(|_| Error::Serialization)
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::ResourceLimit("OpenMLS checkpoint nesting"));
        }
        let tag = self.take(1)?[0];
        Ok(match tag {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => Value::Number(u64::from_be_bytes(self.eight()?).into()),
            4 => Value::Number(i64::from_be_bytes(self.eight()?).into()),
            5 => Number::from_f64(f64::from_be_bytes(self.eight()?))
                .map(Value::Number)
                .ok_or(Error::Serialization)?,
            6 => Value::String(self.string()?),
            7 => {
                let count = self.count()?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(self.value(depth + 1)?);
                }
                Value::Array(items)
            }
            8 => {
                let length = self.length()?;
                Value::Array(
                    self.take(length)?
                        .iter()
                        .map(|byte| Value::Number((*byte).into()))
                        .collect(),
                )
            }
            9 => {
                let count = self.count()?;
                let mut entries = Map::new();
                for _ in 0..count {
                    let key = self.string()?;
                    let item = self.value(depth + 1)?;
                    if entries.insert(key, item).is_some() {
                        return Err(Error::Serialization);
                    }
                }
                Value::Object(entries)
            }
            _ => return Err(Error::Serialization),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(json: &str) -> Value {
        let mut encoded = Vec::new();
        encode_json(json.as_bytes(), &mut encoded).unwrap();
        serde_json::from_slice(&decode_json(&encoded).unwrap()).unwrap()
    }

    #[test]
    fn every_json_shape_decodes_to_an_equal_value() {
        let json = r#"{"a":null,"b":[true,false],"c":-7,"d":18446744073709551615,
            "e":1.5,"f":"text","g":[[1,2],[256],[]],"h":{"nested":[0,255]}}"#;
        assert_eq!(
            round_trip(json),
            serde_json::from_str::<Value>(json).unwrap()
        );
    }

    #[test]
    fn byte_arrays_pack_to_one_byte_per_element_whatever_their_values() {
        let mut low = Vec::new();
        let mut high = Vec::new();
        encode_json(b"[0,1,2,3]", &mut low).unwrap();
        encode_json(b"[255,200,128,99]", &mut high).unwrap();
        assert_eq!(low.len(), 1 + 4 + 4);
        assert_eq!(high.len(), low.len());
    }

    #[test]
    fn state_that_is_not_json_says_where_and_quotes_none_of_it() {
        let error = encode_json(br#"{"k":secret}"#, &mut Vec::new()).unwrap_err();
        let Error::StateJson(cause) = &error else {
            panic!("unexpected {error:?}");
        };
        assert_eq!((cause.line(), cause.column()), (1, 6));
        assert!(!format!("{error:?}").contains("secret"));
        assert_eq!(error.to_string(), Error::Serialization.to_string());
        assert!(error.may_clear());
    }

    #[test]
    fn truncated_trailing_or_deep_input_is_refused() {
        let mut encoded = Vec::new();
        encode_json(br#"{"k":[1,2,3]}"#, &mut encoded).unwrap();
        assert!(decode_json(&encoded[..encoded.len() - 1]).is_err());
        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(decode_json(&trailing).is_err());
        let mut huge_count = vec![7];
        huge_count.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode_json(&huge_count).is_err());
        let mut deep = Vec::new();
        for _ in 0..=MAX_DEPTH + 1 {
            deep.push(7);
            deep.extend_from_slice(&1_u32.to_be_bytes());
        }
        deep.push(0);
        assert!(matches!(
            decode_json(&deep),
            Err(Error::ResourceLimit("OpenMLS checkpoint nesting"))
        ));
        assert!(decode_json(&[10]).is_err());
    }
}
