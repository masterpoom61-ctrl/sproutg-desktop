use crate::values::{clean, list};
use serde_json::{json, Value as V};

// Only operation names go to the scheduler. No profile contents, endpoint,
// credentials or IPC handlers. Lower priorities run first. The JS bridge
// preserves FIFO within a class and ages long-waiting background requests.
pub fn policy(data: &V) -> V {
    let actions = list(&data["actions"]);
    let full_mcc = actions.len() == 1 && actions[0] == "mcc.profile" && data["fullProfile"] == true;
    let read = data["readOnly"] == true;
    let mut priority = if read { 3 } else { 0 };
    for request in actions {
        let rank = match clean(request).as_str() {
            "sheets.writeStatus" => 0,
            "o1.profileByName"
            | "o1.profileByRow"
            | "o1.profilesByRows"
            | "mcc.profile"
            | "company.formMeta"
            | "company.checkDuplicate"
            | "o1.appealRow" => 1,
            "pass.catalog" | "apell.index" | "mcc.overview" => 3,
            _ => 2,
        };
        priority = priority.min(rank);
    }
    json!({"priority":priority,"timeoutMs":if full_mcc{90000}else{30000},
        "retries":if read && !full_mcc{1}else{0}})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writes_and_interactive_reads_ahead_of_background() {
        let meta = |name: &str, read: bool| policy(&json!({"actions":[name],"readOnly":read}));
        assert_eq!(meta("mcc.overview", true)["priority"], 3);
        assert_eq!(meta("o1.profileByRow", true)["priority"], 1);
        assert_eq!(meta("sheets.writeStatus", true)["priority"], 0);
        assert_eq!(meta("mcc.updateCellsBatch", false)["retries"], 0);
    }
}
