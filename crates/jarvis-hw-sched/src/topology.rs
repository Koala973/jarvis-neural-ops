use jarvis_protocol::{CpuCoreKind, CpuTopologyInfo, LogicalCpuInfo};
use std::collections::BTreeMap;
use std::mem::{offset_of, size_of};
use sysinfo::{CpuRefreshKind, System};
use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationCache, RelationProcessorCore, CACHE_RELATIONSHIP,
    GROUP_AFFINITY, PROCESSOR_RELATIONSHIP, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX as Record,
};

pub fn probe_cpu_topology() -> CpuTopologyInfo {
    let mut system = System::new();
    system.refresh_cpu_list(CpuRefreshKind::nothing());
    let brand = system
        .cpus()
        .iter()
        .map(|c| c.brand().trim())
        .find(|s| !s.is_empty())
        .unwrap_or("Unknown CPU")
        .to_owned();
    let count = system.cpus().len();
    let physical = query(RelationProcessorCore)
        .and_then(|data| parse(&data, RelationProcessorCore))
        .filter(|groups| groups.iter().map(|g| g.ids.len()).sum::<usize>() >= count)
        .unwrap_or_else(|| {
            // Without reliable relationships, don't guess which threads are siblings.
            (0..count as u32)
                .map(|id| Group {
                    class: 0,
                    ids: vec![id],
                })
                .collect()
        });
    let caches = query(RelationCache)
        .and_then(|data| parse(&data, RelationCache))
        .unwrap_or_default();
    assemble(brand, physical, caches)
}

fn query(relation: i32) -> Option<Vec<u8>> {
    let mut len = 0;
    // Windows supplies the required byte count on the initial insufficient-buffer call.
    unsafe { GetLogicalProcessorInformationEx(relation, std::ptr::null_mut(), &mut len) };
    if len == 0 || len > 16 * 1024 * 1024 {
        return None;
    }
    let mut data = vec![0; len as usize];
    // The second call may fail if CPUs changed between queries.
    if unsafe { GetLogicalProcessorInformationEx(relation, data.as_mut_ptr().cast(), &mut len) }
        == 0
        || len as usize > data.len()
    {
        return None;
    }
    data.truncate(len as usize);
    Some(data)
}

#[derive(Debug)]
struct Group {
    class: u8,
    ids: Vec<u32>,
}

fn bytes<const N: usize>(data: &[u8], start: usize) -> Option<[u8; N]> {
    data.get(start..start.checked_add(N)?)?.try_into().ok()
}

// Records contain variable-length arrays. Never cast the buffer to a slice of
// fixed-size records, or assume that a trailing record is complete or aligned.
fn parse(mut data: &[u8], relation: i32) -> Option<Vec<Group>> {
    let mut groups = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    while !data.is_empty() {
        let size = u32::from_ne_bytes(bytes(data, offset_of!(Record, Size))?) as usize;
        if size <= offset_of!(Record, Anonymous) || i32::from_ne_bytes(bytes(data, 0)?) != relation
        {
            return None;
        }
        let body = data.get(offset_of!(Record, Anonymous)..size)?;
        data = data.get(size..)?;
        let (class, count, start) = if relation == RelationProcessorCore {
            (
                *body.get(offset_of!(PROCESSOR_RELATIONSHIP, EfficiencyClass))?,
                u16::from_ne_bytes(bytes(body, offset_of!(PROCESSOR_RELATIONSHIP, GroupCount))?),
                offset_of!(PROCESSOR_RELATIONSHIP, GroupMask),
            )
        } else {
            if *body.get(offset_of!(CACHE_RELATIONSHIP, Level))? != 3 {
                continue;
            }
            // Pre-Windows 11 caches carry one GroupMask and no GroupCount.
            (
                0,
                u16::from_ne_bytes(bytes(body, offset_of!(CACHE_RELATIONSHIP, GroupCount))?).max(1),
                offset_of!(CACHE_RELATIONSHIP, Anonymous),
            )
        };
        let mut ids = Vec::new();
        for i in 0..usize::from(count) {
            let offset = start + i * size_of::<GROUP_AFFINITY>();
            let group =
                u16::from_ne_bytes(bytes(body, offset + offset_of!(GROUP_AFFINITY, Group))?);
            let mut mask = usize::from_ne_bytes(bytes(body, offset)?);
            while mask != 0 {
                let id = u32::from(group) * 64 + mask.trailing_zeros();
                if !seen.insert(id) {
                    return None;
                }
                ids.push(id);
                mask &= mask - 1;
            }
        }
        ids.sort_unstable();
        ids.first()?;
        groups.push(Group { class, ids });
    }
    groups.sort_unstable_by_key(|g| g.ids[0]);
    (!groups.is_empty()).then_some(groups)
}

fn assemble(brand: String, physical: Vec<Group>, caches: Vec<Group>) -> CpuTopologyInfo {
    let best = physical.iter().map(|g| g.class).max().unwrap_or_default();
    let hybrid = physical.iter().any(|g| g.class != best);
    let domains: BTreeMap<_, _> = caches
        .iter()
        .enumerate()
        .flat_map(|(i, g)| g.ids.iter().map(move |&id| (id, i as u32)))
        .collect();
    let mut cores = Vec::new();
    for (index, group) in physical.iter().enumerate() {
        for (thread, &logical_id) in group.ids.iter().enumerate() {
            cores.push(LogicalCpuInfo {
                logical_id,
                physical_core_id: index as u32,
                ccd_index: domains.get(&logical_id).copied().unwrap_or_default(),
                is_smt_sibling: thread != 0,
                efficiency_class: group.class,
                kind: if !hybrid {
                    CpuCoreKind::Unified
                } else if group.class == best {
                    CpuCoreKind::Performance
                } else {
                    CpuCoreKind::Efficiency
                },
            });
        }
    }
    cores.sort_unstable_by_key(|c| c.logical_id);
    CpuTopologyInfo {
        brand,
        logical_count: cores.len(),
        physical_count: physical.len(),
        ccd_count: caches.len().max(1),
        has_hybrid_cores: hybrid,
        cores,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn machine_cpu() {
        let t = probe_cpu_topology();
        println!(
            "{}: {} physical, {} logical, {} L3",
            t.brand, t.physical_count, t.logical_count, t.ccd_count
        );
        assert!(!t.brand.is_empty() && t.brand != "Unknown CPU");
        assert!(t.physical_count > 0 && t.logical_count >= t.physical_count && t.ccd_count >= 1);
        assert_eq!(t.logical_count, t.cores.len());
        assert_eq!(
            t.physical_count,
            t.cores.iter().filter(|c| !c.is_smt_sibling).count()
        );
        assert!(t.cores.iter().all(|c| (c.ccd_index as usize) < t.ccd_count));
    }

    #[test]
    fn rejects_truncated_or_zero_size_records() {
        let data = query(RelationProcessorCore).unwrap();
        assert!(parse(&data, RelationProcessorCore).is_some());
        assert!(parse(&data[..data.len() - 1], RelationProcessorCore).is_none());
        assert!(parse(&[0; 32], RelationProcessorCore).is_none());
    }

    #[test]
    fn hybrid_and_noncontiguous_siblings() {
        let t = assemble(
            "mock".into(),
            vec![
                Group {
                    class: 3,
                    ids: vec![0, 8],
                },
                Group {
                    class: 1,
                    ids: vec![1],
                },
            ],
            vec![
                Group {
                    class: 0,
                    ids: vec![0, 8],
                },
                Group {
                    class: 0,
                    ids: vec![1],
                },
            ],
        );
        assert!(t.has_hybrid_cores && t.cores[2].is_smt_sibling);
        assert_eq!(t.cores[2].kind, CpuCoreKind::Performance);
        assert_eq!(t.cores[1].kind, CpuCoreKind::Efficiency);
        assert_eq!(t.cores[1].ccd_index, 1);
        assert_eq!(t.cores[2].ccd_index, 0);
    }
}
