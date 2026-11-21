//! Binary ingestion decoding shared by the service and experiments.
use super::*;
#[cfg(feature = "experiments")]
pub(crate) fn decode(encoded: &[u8], man: &Value) -> BTreeMap<String, Vec<Row>> {
    decode_limit(encoded, man, CAP)
}
#[cfg(feature = "experiments")]
pub(crate) fn decode_limit(
    encoded: &[u8],
    man: &Value,
    limit: usize,
) -> BTreeMap<String, Vec<Row>> {
    decode_window(encoded, man, limit, 27)
}
pub(crate) fn decode_window(
    encoded: &[u8],
    man: &Value,
    limit: usize,
    window_log: u32,
) -> BTreeMap<String, Vec<Row>> {
    assert!(encoded.len() <= CAP);
    let mut decoded = vec![];
    let mut decoder = zstd::stream::read::Decoder::new(encoded).unwrap();
    decoder.window_log_max(window_log).unwrap();
    decoder
        .take((limit + 1) as u64)
        .read_to_end(&mut decoded)
        .unwrap();
    assert!(decoded.len() <= limit);
    let mut groups = BTreeMap::new();
    decode_multipart(&decoded, man["boundary"].as_str().unwrap(), &mut groups);
    // Resolve column rules once per table; per-cell JSON lookups dominated decode.
    let run = man["fixture_manifest"]["run_id"].as_str().map(str::as_bytes);
    for (t, rows) in &groups {
        assert!(man["fingerprints"].get(t).is_some());
        let rules: Vec<_> = cols(man, t)
            .into_iter()
            .enumerate()
            .map(|(i, (name, kind))| {
                let required =
                    man["fixture_manifest"]["tables"][t]["columns"][i]["is_nullable"] == "NO";
                let width = match kind.as_str() {
                    "integer" => Some(4),
                    "bigint" | "timestamp with time zone" | "double precision" => Some(8),
                    "boolean" => Some(1),
                    "uuid" => Some(16),
                    _ => None,
                };
                (required, name == "run_id", kind == "text", kind == "boolean", width)
            })
            .collect();
        for r in rows {
            assert_eq!(r.len(), rules.len());
            for (v, &(required, is_run, text, boolean, width)) in r.iter().zip(&rules) {
                if required {
                    assert!(v.is_some());
                }
                if is_run {
                    assert_eq!(v.as_deref(), Some(run.unwrap()));
                }
                if let Some(v) = v {
                    if text {
                        std::str::from_utf8(v).unwrap();
                    }
                    if boolean {
                        assert!(v == &[0] || v == &[1]);
                    }
                    if let Some(n) = width {
                        assert_eq!(v.len(), n)
                    }
                }
            }
        }
    }
    groups
}

/// Validate COPY cells while borrowed from the bounded decompression buffer.
/// The hot sampler path can retain numeric fields and dictionary IDs directly.
/// `limit` and `window_log` bound what a small compressed body can expand to.
pub(crate) fn visit(encoded:&[u8],man:&Value,limit:usize,window_log:u32,mut visit:impl FnMut(&str,&[Option<&[u8]>])) {
    let mut decoded=vec![];let mut decoder=zstd::stream::read::Decoder::new(encoded).unwrap();decoder.window_log_max(window_log).unwrap();
    decoder.take((limit+1) as u64).read_to_end(&mut decoded).unwrap();assert!(decoded.len()<=limit);
    let marker=format!("--{}",man["boundary"].as_str().unwrap());let mut b=decoded.as_slice();
    loop {
        assert_eq!(take(&mut b,marker.len()),marker.as_bytes());
        if b.starts_with(b"--\r\n") {take(&mut b,4);assert!(b.is_empty());break;}
        assert_eq!(take(&mut b,2),b"\r\n");let end=b.windows(4).position(|w|w==b"\r\n\r\n").unwrap();
        let h=std::str::from_utf8(take(&mut b,end)).unwrap();take(&mut b,4);
        let table=h.lines().find_map(|l|l.strip_prefix("X-Table: public.")).unwrap().trim();
        assert!(table.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'));assert!(h.contains("X-Format: binary"));assert!(man["fingerprints"].get(table).is_some());
        let rules:Vec<_>=cols(man,table).into_iter().enumerate().map(|(i,(name,kind))| {
            let width=match kind.as_str(){"integer"=>Some(4),"bigint"|"timestamp with time zone"|"double precision"=>Some(8),"boolean"=>Some(1),"uuid"=>Some(16),_=>None};
            (man["fixture_manifest"]["tables"][table]["columns"][i]["is_nullable"]=="NO",name=="run_id",kind=="text",kind=="boolean",width)
        }).collect();
        assert_eq!(take(&mut b,19),b"PGCOPY\n\xff\r\n\0\0\0\0\0\0\0\0\0");
        let mut row=Vec::with_capacity(rules.len());
        loop {
            crate::engine::memory::row();let n=i16::from_be_bytes(take(&mut b,2).try_into().unwrap());if n== -1 {break;}
            assert!((1..128).contains(&n));assert_eq!(n as usize,rules.len());row.clear();
            for &(required,is_run,text,boolean,width) in &rules {
                let len=i32v(take(&mut b,4));assert!(len>= -1);
                let v=if len== -1 {None}else{Some(take(&mut b,len as usize))};
                if required{assert!(v.is_some());}if is_run{assert_eq!(v,Some(man["fixture_manifest"]["run_id"].as_str().unwrap().as_bytes()));}
                if let Some(v)=v {if text{std::str::from_utf8(v).unwrap();}if boolean{assert!(v==[0]||v==[1]);}if let Some(n)=width{assert_eq!(v.len(),n);}}
                row.push(v);
            }
            visit(table,&row);
        }
        assert_eq!(take(&mut b,2),b"\r\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compress(bytes:&[u8],window_log:u32)->Vec<u8> {
        let mut encoder=zstd::stream::write::Encoder::new(vec![],1).unwrap();encoder.window_log(window_log).unwrap();
        std::io::Write::write_all(&mut encoder,bytes).unwrap();encoder.finish().unwrap()
    }
    fn panic_message(encoded:&[u8],limit:usize)->String {
        let panic=std::panic::catch_unwind(|| visit(encoded,&json!({}),limit,18,|_,_|{})).unwrap_err();
        panic.downcast_ref::<String>().cloned().or_else(||panic.downcast_ref::<&str>().map(|m|m.to_string())).unwrap()
    }
    #[test]
    fn decompression_is_bounded_by_output_and_window() {
        let zeros=vec![0u8;64*1024];
        assert!(panic_message(&compress(&zeros,17),1024).contains("decoded.len() <= limit"));
        assert!(panic_message(&compress(&zeros,24),1<<20).contains("too much memory"));
    }
}
