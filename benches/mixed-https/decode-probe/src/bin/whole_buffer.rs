use std::{hint::black_box, io::Read, time::Instant};
fn main() {
    let input=std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let expected=std::fs::read(std::env::args().nth(2).unwrap()).unwrap();
    for round in 0..3 {
        for mode in if round%2==0 {[0,1]} else {[1,0]} {
            let start=Instant::now();
            for _ in 0..10000 {
                let mut output=if mode==0 {Vec::new()} else {vec![0;expected.len()]};
                if mode==0 {
                    flate2::read::MultiGzDecoder::new(black_box(&input[..])).take(16*1024*1024+1).read_to_end(&mut output).unwrap();
                } else {
                    unsafe {
                        let d=libdeflate_sys::libdeflate_alloc_decompressor(); assert!(!d.is_null());
                        let (mut consumed,mut written)=(0,0);
                        let result=libdeflate_sys::libdeflate_gzip_decompress_ex(d,input.as_ptr().cast(),input.len(),output.as_mut_ptr().cast(),output.len(),&mut consumed,&mut written);
                        libdeflate_sys::libdeflate_free_decompressor(d);
                        assert_eq!(result,libdeflate_sys::libdeflate_result_LIBDEFLATE_SUCCESS);
                        assert_eq!((consumed,written),(input.len(),expected.len()));
                    }
                }
                assert_eq!(black_box(&output),&expected);
            }
            println!("round={},decoder={},us={:.3}",round+1,if mode==0 {"system-zlib"} else {"libdeflate"},start.elapsed().as_secs_f64()*100.0);
        }
    }
}
