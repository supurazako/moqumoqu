//! Location and Range Filter evaluation for subscriptions and fetches.

use std::collections::BTreeMap;

use moqumoqu::control::{self, LocationFilter};
use moqumoqu::params::{self, Entry, RangeFilter, Value};

use crate::cache::CachedObject;

#[derive(Clone, Default)]
pub struct FilterSet {
    location: Option<LocationFilter>,
    start: (u64, u64),
    end: (u64, u64),
    ranges: Vec<(u64, RangeFilter)>,
}

impl FilterSet {
    pub fn from_parameters(parameters: &[Entry], largest: Option<(u64, u64)>) -> Self {
        let location = parameters
            .iter()
            .find_map(control::location_filter_from_entry);
        let ranges = parameters
            .iter()
            .filter_map(|entry| {
                if matches!(
                    entry.kind,
                    params::SUBGROUP_FILTER
                        | params::OBJECT_ID_FILTER
                        | params::PRIORITY_FILTER
                        | params::OBJECT_PROPERTY_FILTER
                        | params::TRACK_PROPERTY_FILTER
                ) && let Value::RangeFilter(filter) = &entry.value
                {
                    Some((entry.kind, filter.clone()))
                } else {
                    None
                }
            })
            .collect();
        Self::new(location, ranges, largest)
    }

    pub fn new(
        location: Option<LocationFilter>,
        ranges: Vec<(u64, RangeFilter)>,
        largest: Option<(u64, u64)>,
    ) -> Self {
        let largest = largest.unwrap_or((0, 0));
        let (start, end) = match location {
            None | Some(LocationFilter::None) => ((0, 0), (u64::MAX, u64::MAX)),
            Some(LocationFilter::NextObject) => (
                (largest.0, largest.1.saturating_add(1)),
                (u64::MAX, u64::MAX),
            ),
            Some(LocationFilter::RelativeStart { start_group }) => (
                (largest.0.saturating_add(1).saturating_sub(start_group), 0),
                (u64::MAX, u64::MAX),
            ),
            Some(LocationFilter::AbsoluteStart { group, object }) => {
                ((group, object), (u64::MAX, u64::MAX))
            }
            Some(LocationFilter::AbsoluteStartGroupEnd {
                start_group,
                start_object,
                end_group,
            }) => ((start_group, start_object), (end_group, u64::MAX)),
            Some(LocationFilter::AbsoluteRange {
                start_group,
                start_object,
                end_group,
                end_object,
            }) => ((start_group, start_object), (end_group, end_object)),
        };
        Self {
            location,
            start,
            end,
            ranges,
        }
    }

    pub fn matches(
        &self,
        group: u64,
        object: u64,
        subgroup_id: Option<u64>,
        priority: u8,
        properties: &[Entry],
    ) -> bool {
        let location = (group, object);
        location >= self.start
            && location <= self.end
            && self.matches_ranges(subgroup_id, object, priority, properties)
    }

    pub fn location(&self) -> Option<LocationFilter> {
        self.location
    }

    pub fn range_filters(&self) -> Vec<(u64, RangeFilter)> {
        self.ranges.clone()
    }

    pub fn matches_cached_ranges(&self, object: &CachedObject) -> bool {
        let properties = params::parse_properties(&object.properties).unwrap_or_default();
        self.matches_ranges(
            object.subgroup_id,
            object.object,
            object.priority,
            &properties,
        )
    }

    /// Evaluates only TRACK_PROPERTY_FILTER entries against track properties.
    pub fn matches_track_properties(&self, properties: &[Entry]) -> bool {
        let mut sets: BTreeMap<u8, Vec<&(u64, RangeFilter)>> = BTreeMap::new();
        for entry in &self.ranges {
            if entry.0 == params::TRACK_PROPERTY_FILTER {
                sets.entry(entry.1.set_id).or_default().push(entry);
            }
        }
        if sets.is_empty() {
            return true;
        }
        sets.values().any(|set| {
            set.iter().all(|(_, filter)| {
                filter
                    .property_type
                    .and_then(|kind| properties.iter().find(|entry| entry.kind == kind))
                    .is_some_and(|entry| {
                        if let Value::VarInt(value) = entry.value {
                            filter.matches(value)
                        } else {
                            false
                        }
                    })
            })
        })
    }

    fn matches_ranges(
        &self,
        subgroup_id: Option<u64>,
        object_id: u64,
        priority: u8,
        properties: &[Entry],
    ) -> bool {
        if self.ranges.is_empty() {
            return true;
        }
        let mut sets: BTreeMap<u8, Vec<&(u64, RangeFilter)>> = BTreeMap::new();
        for entry in &self.ranges {
            sets.entry(entry.1.set_id).or_default().push(entry);
        }
        sets.values().any(|set| {
            set.iter().all(|(kind, filter)| match *kind {
                params::SUBGROUP_FILTER => {
                    subgroup_id.is_some_and(|subgroup| filter.matches(subgroup))
                }
                params::OBJECT_ID_FILTER => filter.matches(object_id),
                params::PRIORITY_FILTER => filter.matches(u64::from(priority)),
                params::OBJECT_PROPERTY_FILTER => filter
                    .property_type
                    .and_then(|kind| properties.iter().find(|entry| entry.kind == kind))
                    .is_some_and(|entry| {
                        if let Value::VarInt(value) = entry.value {
                            filter.matches(value)
                        } else {
                            false
                        }
                    }),
                // Track property filters select tracks, not objects.
                params::TRACK_PROPERTY_FILTER => true,
                _ => true,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moqumoqu::params::Range;

    fn range(kind: u64, set_id: u8, start: u64, end: u64) -> Entry {
        Entry {
            kind,
            value: Value::RangeFilter(
                RangeFilter::new(
                    set_id,
                    None,
                    vec![Range {
                        start,
                        end: Some(end),
                    }],
                )
                .unwrap(),
            ),
        }
    }

    #[test]
    fn priority_and_object_filters_combine_by_set_id() {
        let filters = [
            range(params::PRIORITY_FILTER, 0, 190, 210),
            range(params::OBJECT_ID_FILTER, 0, 0, 0),
        ];
        let set = FilterSet::from_parameters(&filters, Some((10, 0)));
        assert!(set.matches(11, 0, None, 200, &[]));
        assert!(!set.matches(11, 0, None, 100, &[]));
        assert!(!set.matches(11, 1, None, 200, &[]));
    }

    #[test]
    fn next_object_starts_after_the_largest_location() {
        let set = FilterSet::new(Some(LocationFilter::NextObject), Vec::new(), Some((10, 4)));
        assert!(!set.matches(10, 4, None, 128, &[]));
        assert!(set.matches(10, 5, None, 128, &[]));
        assert!(set.matches(11, 0, None, 128, &[]));
    }

    #[test]
    fn object_property_filter_reads_varint_properties() {
        let filter = Entry {
            kind: params::OBJECT_PROPERTY_FILTER,
            value: Value::RangeFilter(
                RangeFilter::new(
                    0,
                    Some(0x10),
                    vec![Range {
                        start: 100,
                        end: Some(200),
                    }],
                )
                .unwrap(),
            ),
        };
        let property = Entry {
            kind: 0x10,
            value: Value::VarInt(150),
        };
        let set = FilterSet::from_parameters(&[filter], None);
        assert!(set.matches(0, 0, None, 128, &[property]));
    }
    #[test]
    fn track_property_filters_match_track_properties() {
        let filter = Entry {
            kind: params::TRACK_PROPERTY_FILTER,
            value: Value::RangeFilter(
                RangeFilter::new(
                    0,
                    Some(0x02),
                    vec![Range {
                        start: 500,
                        end: Some(500),
                    }],
                )
                .unwrap(),
            ),
        };
        let set = FilterSet::from_parameters(&[filter], None);
        assert!(set.matches_track_properties(&[Entry {
            kind: 0x02,
            value: Value::VarInt(500),
        }]));
        assert!(!set.matches_track_properties(&[Entry {
            kind: 0x02,
            value: Value::VarInt(100),
        }]));
        assert!(FilterSet::default().matches_track_properties(&[]));
    }
}
