//! Pins the set of calls that leave the instance unchanged.

use sabnzbd_core::Call;
use std::collections::HashSet;

#[test]
fn read_calls_match_the_fifteen_in_the_core_spec() {
    let reads: HashSet<_> = Call::ALL
        .iter()
        .copied()
        .filter(|call| call.is_read())
        .collect();
    assert_eq!(
        reads,
        HashSet::from([
            Call::Version,
            Call::CheckCredential,
            Call::QueueList,
            Call::QueueFiles,
            Call::HistoryList,
            Call::HistoryListIfChanged,
            Call::InstanceStatus,
            Call::InstanceWarnings,
            Call::InstanceCategories,
            Call::InstanceScripts,
            Call::InstanceLog,
            Call::InstanceTranslate,
            Call::ServersStatistics,
            Call::ServersTest,
            Call::InstanceConfigGet,
        ])
    );
}
