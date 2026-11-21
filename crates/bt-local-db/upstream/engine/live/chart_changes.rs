//! Bounded invalidation journal for live viewers. No persisted format changes.
use super::*;
const CAPACITY:usize=128;
#[derive(Default)]
pub(super) struct Changes {
    revision:u64,
    retained_after:u64,
    ranges:std::collections::VecDeque<(u64,i64,i64)>,
    window:Option<Instant>,
    window_after:u64,
}
impl Changes {
    pub(super) fn note(&mut self,start:i64,end:i64) {
        if start>=end{return;}
        if !self.window.is_some_and(|w|w.elapsed()<Duration::from_secs(1)) {
            self.window=Some(Instant::now());
            self.window_after=self.revision;
        }
        self.revision+=1;
        let (mut start,mut end)=(start,end);
        // Coalesce only touching/overlapping intervals in this collection window.
        // A late batch and a live batch must never invalidate the unchanged gap.
        // Remove and append merged entries so eviction stays revision-ordered.
        let mut i=0;
        while i<self.ranges.len() {
            let (revision,left,right)=self.ranges[i];
            if revision>self.window_after && left<=end && start<=right {
                start=start.min(left);
                end=end.max(right);
                self.ranges.remove(i);
                i=0;
            } else {i+=1;}
        }
        self.ranges.push_back((self.revision,start,end));
        if self.ranges.len()>CAPACITY {
            self.retained_after=self.ranges.pop_front().unwrap().0;
        }
    }
    pub(super) fn snapshot(&self)->Value {
        json!({"revision":self.revision,"retained_after":self.retained_after,
            "ranges":self.ranges.iter().map(|&(revision,start,end)|json!({"revision":revision,"start_us":start,"end_us":end})).collect::<Vec<_>>()})
    }
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn late_and_live_batches_do_not_replay_the_gap() {
        let mut c=Changes::default();
        for _ in 0..1000 {
            c.note(1_000_000,2_000_000);
            c.note(241_000_000,242_000_000);
        }
        let v=c.snapshot();
        assert_eq!(v["ranges"],json!([
            {"revision":1999,"start_us":1_000_000,"end_us":2_000_000},
            {"revision":2000,"start_us":241_000_000,"end_us":242_000_000}]));
        assert_eq!(v["retained_after"],0);
    }
    #[test] fn touching_ranges_merge_transitively_with_a_new_revision() {
        let mut c=Changes::default();
        c.note(100,200);c.note(300,400);c.note(10,20);
        c.note(200,300);
        assert_eq!(c.snapshot()["ranges"],json!([
            {"revision":3,"start_us":10,"end_us":20},
            {"revision":4,"start_us":100,"end_us":400}]));
        // A viewer at revision 3 must see the merged invalidation again.
        c.window=None;c.note(150,160);
        assert_eq!(c.ranges.len(),3);
        assert_eq!(c.ranges.back(),Some(&(5,150,160)));
    }
    #[test] fn disjoint_overflow_reports_eviction_in_revision_order() {
        let mut c=Changes::default();
        c.note(100,200);c.note(5,10);c.note(110,120);
        for i in 0..CAPACITY {c.note(1000+3*i as i64,1001+3*i as i64);}
        let v=c.snapshot();assert_eq!(v["ranges"].as_array().unwrap().len(),CAPACITY);
        assert_eq!(v["retained_after"],3);assert_eq!(v["revision"],131);
        c.note(0,0);assert_eq!(c.snapshot()["revision"],131);
    }
}
