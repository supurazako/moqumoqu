//! Bounded per-track object cache used by TRACK_STATUS and FETCH.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use bytes::Bytes;
use moqumoqu::control::LocationFilter;

#[derive(Clone)]
pub struct CachedObject {
    pub group: u64,
    pub object: u64,
    pub subgroup_id: Option<u64>,
    pub priority: u8,
    pub properties: Bytes,
    pub payload: Bytes,
    pub datagram: bool,
    pub received_at: Instant,
}

impl CachedObject {
    fn bytes(&self) -> usize {
        self.properties.len() + self.payload.len()
    }

    pub fn is_expired(&self, timeout: Option<Duration>) -> bool {
        timeout.is_some_and(|timeout| !timeout.is_zero() && self.received_at.elapsed() > timeout)
    }
}

pub struct ObjectCache {
    objects: BTreeMap<(u64, u64), CachedObject>,
    order: VecDeque<(u64, u64)>,
    max_objects: usize,
    max_bytes: usize,
    bytes: usize,
}

impl ObjectCache {
    pub fn new(max_objects: usize, max_bytes: usize) -> Self {
        Self {
            objects: BTreeMap::new(),
            order: VecDeque::new(),
            max_objects,
            max_bytes,
            bytes: 0,
        }
    }

    pub fn insert(&mut self, object: CachedObject) {
        let key = (object.group, object.object);
        if let Some(old) = self.objects.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes());
        }
        self.bytes += object.bytes();
        self.objects.insert(key, object);
        self.order.push_back(key);

        while self.objects.len() > self.max_objects || self.bytes > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.objects.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(old.bytes());
            }
        }
    }

    pub fn select(
        &self,
        filter: Option<&LocationFilter>,
        largest: Option<(u64, u64)>,
    ) -> Vec<CachedObject> {
        let largest = largest.unwrap_or((0, 0));
        let (start, end) = match filter {
            None | Some(LocationFilter::None) | Some(LocationFilter::NextObject) => {
                ((0, 0), (u64::MAX, u64::MAX))
            }
            Some(LocationFilter::RelativeStart { start_group }) => {
                let group = largest.0.saturating_add(1).saturating_sub(*start_group);
                ((group, 0), (u64::MAX, u64::MAX))
            }
            Some(LocationFilter::AbsoluteStart { group, object }) => {
                ((*group, *object), (u64::MAX, u64::MAX))
            }
            Some(LocationFilter::AbsoluteStartGroupEnd {
                start_group,
                start_object,
                end_group,
            }) => ((*start_group, *start_object), (*end_group, u64::MAX)),
            Some(LocationFilter::AbsoluteRange {
                start_group,
                start_object,
                end_group,
                end_object,
            }) => ((*start_group, *start_object), (*end_group, *end_object)),
        };
        self.objects
            .range(start..=end)
            .map(|(_, object)| object.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(group: u64, object: u64) -> CachedObject {
        CachedObject {
            group,
            object,
            subgroup_id: Some(0),
            priority: 200,
            properties: Bytes::new(),
            payload: Bytes::from_static(b"x"),
            datagram: true,
            received_at: Instant::now(),
        }
    }

    #[test]
    fn selects_a_location_range() {
        let mut cache = ObjectCache::new(10, 1024);
        for group in 1..=3 {
            cache.insert(object(group, 0));
            cache.insert(object(group, 1));
        }
        let selected = cache.select(
            Some(&LocationFilter::AbsoluteRange {
                start_group: 2,
                start_object: 1,
                end_group: 3,
                end_object: 0,
            }),
            Some((3, 1)),
        );
        assert_eq!(selected.len(), 2);
        assert_eq!((selected[0].group, selected[0].object), (2, 1));
        assert_eq!((selected[1].group, selected[1].object), (3, 0));
    }

    #[test]
    fn evicts_oldest_objects() {
        let mut cache = ObjectCache::new(2, 1024);
        cache.insert(object(1, 0));
        cache.insert(object(2, 0));
        cache.insert(object(3, 0));
        assert_eq!(cache.select(None, Some((3, 0))).len(), 2);
    }
    #[test]
    fn expired_objects_are_detected() {
        let mut object = object(1, 0);
        object.received_at = Instant::now() - Duration::from_millis(100);
        assert!(object.is_expired(Some(Duration::from_millis(50))));
        assert!(!object.is_expired(Some(Duration::from_millis(200))));
        assert!(!object.is_expired(None));
    }
}
