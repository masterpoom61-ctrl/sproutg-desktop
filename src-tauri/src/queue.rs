//! Single owner for the disk journal. No locks are held during a Google call.
use crate::{core_call, err, now, s, store, Desktop, Res, V};
use serde_json::json;
use sproutg_core::wal;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::sync::{oneshot, Notify};

const WAL: &str = "sproutg-pending-writes.wal.json";
fn empty() -> V {
    json!({"schemaVersion":1,"revision":0,"writtenAt":0,"completedIds":[],"items":[]})
}
fn validate(doc: &V) -> Res<()> {
    if doc["schemaVersion"] != 1
        || !doc["completedIds"].is_array()
        || !doc["items"].is_array()
        || doc["revision"].as_u64().unwrap_or_default() == 0
    {
        return Err("Неизвестный формат журнала записей".into());
    }
    let mut ids = HashSet::new();
    for x in doc["items"].as_array().unwrap() {
        if s(&x["id"]).is_empty()
            || !ids.insert(s(&x["id"]))
            || x["seq"].as_u64().unwrap_or_default() == 0
            || store::normalize_url(s(&x["endpointKey"])).is_none()
            || core_call("normalize", x.clone()).is_null()
        {
            return Err("Запись в журнале повреждена. Исходный журнал оставлен на месте.".into());
        }
    }
    Ok(())
}
fn load(path: &Path) -> Res<V> {
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (begin, end) = raw
        .trim_end()
        .rsplit_once(",\"checksum\":\"")
        .ok_or("Журнал без контрольной суммы")?;
    if end.strip_suffix("\"}") != Some(wal::checksum(&format!("{begin}}}")).as_str()) {
        return Err("Контрольная сумма журнала не совпала. Отправка остановлена.".into());
    }
    let mut doc: V = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(sealed) = doc.get("protectedItems") {
        doc["items"] = crate::secrets::unseal(sealed)?;
        doc.as_object_mut().unwrap().remove("protectedItems");
    }
    validate(&doc)?;
    doc.as_object_mut().unwrap().remove("checksum");
    Ok(doc)
}
fn save(path: &Path, doc: &mut V) -> Res<()> {
    doc["revision"] = json!(doc["revision"].as_u64().unwrap_or_default() + 1);
    doc["writtenAt"] = json!(now());
    let data = if list(&doc["items"])
        .iter()
        .any(|x| x["payload"]["updates"]["F"].is_string())
    {
        let mut disk = doc.clone();
        disk["protectedItems"] = crate::secrets::seal(&disk["items"])?;
        disk["items"] = V::Null;
        disk.to_string()
    } else {
        doc.to_string()
    };
    wal::commit(path, &data, &wal::checksum(&data)).map_err(|e| e.to_string())
}
pub fn migrate(home: &Path, dir: &Path, old: &V) -> Res<()> {
    let path = dir.join(WAL);
    if path.exists() {
        load(&path)?;
        return Ok(());
    }
    let legacy = home.join(WAL);
    let snap = &old["pendingWritesSnapshot"];
    let mut data = if legacy.exists() {
        let mut v = load(&legacy)?;
        if snap["revision"].as_u64().unwrap_or_default()
            > v["revision"].as_u64().unwrap_or_default()
        {
            return Err(
                "Предыдущий клиент содержит более свежую очередь. Завершите синхронизацию в нём."
                    .into(),
            );
        }
        if snap["revision"] == v["revision"]
            && snap["items"].is_array()
            && snap["items"] != v["items"]
        {
            return Err("Снимок и журнал предыдущей версии расходятся.".into());
        }
        if let Some(items) = v["items"].as_array_mut() {
            for x in items {
                if x["writerId"].is_string() {
                    x["probe"] = json!(true);
                }
            }
        }
        v
    } else {
        if home.join(format!("{WAL}.bak")).exists()
            || [
                &old["pendingWrites"],
                &old["pendingWritesBackup"],
                &snap["items"],
            ]
            .iter()
            .any(|a| a.as_array().is_some_and(|a| !a.is_empty()))
        {
            return Err(
                "Не найден актуальный журнал для переноса очереди. Исходные данные сохранены."
                    .into(),
            );
        }
        empty()
    };
    save(&path, &mut data)
}
fn list(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn arr(v: &mut V) -> &mut Vec<V> {
    v.as_array_mut().expect("checked journal schema")
}
fn complete(doc: &mut V, id: &V) {
    arr(&mut doc["items"]).retain(|x| x["id"] != *id);
    let ids = arr(&mut doc["completedIds"]);
    ids.push(id.clone());
    if ids.len() > 5000 {
        ids.drain(..ids.len() - 5000);
    }
}
fn ack(x: &V) -> V {
    let mut a =
        json!({"ok":true,"durable":true,"queued":true,"writeId":x["id"],"action":x["action"]});
    if x["kind"] == "cells" {
        a["applied"] = x["payload"]["updates"].clone()
    }
    if let Some(flag) = x["payload"]["enabled"].as_bool() {
        a[if x["action"] == "o1.setNumber" {
            "active"
        } else {
            "isDeleted"
        }] = json!(flag)
    }
    if x["lastError"].is_string() {
        a["retrying"] = json!(x["blocked"] != true);
        for k in ["blocked", "lastError", "lastErrorCode"] {
            a[k] = x[k].clone()
        }
    }
    a
}
fn target(x: &V) -> V {
    let p = &x["payload"];
    match s(&x["action"]) {
        "mcc.updateProfileName" => {
            json!({"profileName":p["value"],"oldProfileName":p["oldProfileName"]})
        }
        "pass.updateCell" => {
            json!({"col":p["col"],"value":p["value"],"expectedValue":p["identity"]["expectedValue"]})
        }
        a if a.starts_with("mcc.") => {
            json!({"profileName":p["identity"].get("profileName").unwrap_or(&p["profileName"]),"accountName":s(&p["identity"]["accountName"])})
        }
        a if a.starts_with("o1.") => {
            json!({"row":p["row"],"profileName":p["identity"]["profileName"]})
        }
        _ => json!({}),
    }
}
pub struct Book {
    file: PathBuf,
    doc: V,
    writer: String,
    seq: u64,
    busy: Vec<V>,
    pub fault: String,
    confirmations: Vec<V>,
    count: u64,
    wait: HashMap<String, oneshot::Sender<V>>,
}
impl Book {
    pub fn open(dir: &Path, writer: String) -> Res<Self> {
        let file = dir.join(WAL);
        let doc = load(&file)?;
        let mut seq = core_call(
            "sequence",
            json!({"lastSequence":now(),"completedIds":doc["completedIds"]}),
        )
        .as_u64()
        .unwrap_or_default();
        for x in list(&doc["items"]) {
            seq = seq.max(x["seq"].as_u64().unwrap_or_default());
        }
        Ok(Self {
            file,
            doc,
            writer,
            seq,
            busy: vec![],
            fault: String::new(),
            count: 0,
            confirmations: vec![],
            wait: HashMap::new(),
        })
    }
    fn persist(&mut self, mut next: V) -> Res<()> {
        if let Err(e) = save(&self.file, &mut next) {
            self.fault = format!("Не удалось записать журнал. {e}");
            return Err(self.fault.clone());
        }
        self.doc = next;
        Ok(())
    }
    pub fn pending(&self) -> usize {
        list(&self.doc["items"]).len()
    }
    fn reply(&mut self, id: &V, response: V) {
        if let Some(sender) = self.wait.remove(s(id)) {
            let _ = sender.send(response);
        }
    }
    pub fn info(&self, endpoint: &str, version: &str, compatible: bool) -> V {
        let items = list(&self.doc["items"]);
        let blocked = list(&self.plan(endpoint)["blocked"]).len();
        let other = items
            .iter()
            .filter(|x| x["endpointKey"] != endpoint)
            .count();
        let last = items
            .iter()
            .rev()
            .find(|x| x["lastError"].is_string())
            .unwrap_or(&V::Null);
        json!({"pending":items.len(),"inflight":self.busy.len(),"blocked":blocked,"blockedEndpoint":other,
            "backendCompatible":compatible,"backendVersion":version,"minimumWriteBackendVersion":"2.4.1",
            "blockedBackend":if compatible {0}else{items.len()-other},"confirmationRevision":self.count,
            "confirmedWrites":self.confirmations,"integrityBlocked":!self.fault.is_empty(),
            "lastError":if self.fault.is_empty(){s(&last["lastError"])}else{self.fault.as_str()},
            "lastErrorCode":last["lastErrorCode"],"lastAppliedAt":self.confirmations.last().map(|x|x["confirmedAt"].clone())})
    }
    fn plan(&self, url: &str) -> V {
        core_call(
            "plan",
            json!({"items":self.doc["items"],"now":now(),"endpoint":url,"inflight":self.busy}),
        )
    }
    fn add(&mut self, endpoint: &str, action: &str, payload: V) -> Res<(V, oneshot::Receiver<V>)> {
        if endpoint.is_empty() {
            return Err("Сначала укажите адрес SproutG.Web.".into());
        }
        if !self.fault.is_empty() {
            return Err(self.fault.clone());
        }
        let mut p = core_call("normalize", json!({"action":action,"payload":payload}));
        if p.is_null() {
            return Err("Неверные данные для сохранения.".into());
        }
        let cells = matches!(action, "o1.updateCells" | "mcc.updateCells");
        let amount = if action == "o1.updateCells" {
            "BS"
        } else {
            "X"
        };
        if cells && p["updates"].get(amount).is_some() {
            let val = &p["updates"][amount];
            let text = val
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| val.to_string());
            let formatted = core_call("expense", json!(text));
            if formatted.is_null() {
                return Err("Укажите сумму с точностью до сотых.".into());
            }
            p["updates"][amount] = formatted;
        }
        self.seq += 1;
        let id = format!("write-{}-{}", now(), self.seq);
        let mut x = json!({"action":action,"payload":p,"kind":if cells{"cells"}else{"direct"},"endpointKey":endpoint,
            "id":id,"createdAt":now(),"seq":self.seq,"attempts":0,"blocked":false,"nextAttemptAt":0});
        let mut next = self.doc.clone();
        let changes = core_call(
            "enqueue",
            json!({"items":next["items"],"inflight":self.busy,"item":x}),
        );
        if action == "pass.updateCell" {
            x["payload"]["identity"]["expectedValue"] = changes["expectedValue"].clone();
        }
        let mut replaced = vec![];
        for change in list(&changes["changes"]) {
            if change[1].is_null() {
                complete(&mut next, &change[0]);
                replaced.push(change[0].clone())
            } else if let Some(item) = arr(&mut next["items"])
                .iter_mut()
                .find(|i| i["id"] == change[0])
            {
                item["payload"]["updates"] = change[1].clone()
            }
        }
        arr(&mut next["items"]).push(x.clone());
        self.persist(next)?;
        for old in replaced {
            self.reply(&old, json!({"ok":true,"superseded":true,"applied":{}}));
        }
        let (tx, rx) = oneshot::channel();
        self.wait.insert(id, tx);
        Ok((x, rx))
    }
    pub fn resolve(&mut self, ids: &V, archive: bool) -> Res<V> {
        let selected: Vec<_> = list(&self.doc["items"])
            .iter()
            .filter(|x| x["blocked"] == true && (!ids.is_array() || list(ids).contains(&x["id"])))
            .map(|x| x["id"].clone())
            .collect();
        let mut next = self.doc.clone();
        if archive {
            let diag = core_call("plan", json!({"items":next["items"],"seeds":selected}));
            let affected = list(&diag["blocked"]);
            if affected.iter().any(|id| self.busy.contains(id)) {
                return Err("Дождитесь сохранения.".into());
            }
            let rows: Vec<_> = list(&next["items"])
                .iter()
                .filter(|x| affected.contains(&x["id"]))
                .collect();
            let out = self
                .file
                .with_file_name(format!("archive-{}.json", uuid::Uuid::new_v4()));
            let saved =
                json!({"protectedItems":crate::secrets::seal(&json!(rows))?,"archivedAt":now()});
            store::atomic(&out, &saved)?;
            if store::read(&out)? != saved {
                return Err("Ошибка проверки архива".into());
            }
            for id in affected {
                complete(&mut next, id);
            }
            self.persist(next)?;
            return Ok(json!({"ok":true,"archived":affected.len()}));
        }
        for item in arr(&mut next["items"]) {
            if selected.contains(&item["id"]) {
                item["blocked"] = json!(false);
                item["nextAttemptAt"] = json!(0);
                item["lastError"] = V::Null;
            }
        }
        self.persist(next)?;
        Ok(json!({"ok":true,"retried":selected.len()}))
    }
    fn take(&mut self, endpoint: &str) -> Res<Vec<V>> {
        if !self.busy.is_empty() || self.pending() == 0 || !self.fault.is_empty() {
            return Ok(vec![]);
        }
        let plan = self.plan(endpoint);
        let ready = list(&plan["ready"]);
        let deps = list(&plan["dependencies"]);
        let mut batch: Vec<V> = vec![];
        let mut identities = HashSet::new();
        for row in list(&self.doc["items"]) {
            if !ready.contains(&row["id"]) || deps.iter().any(|pair| pair[0] == row["id"]) {
                continue;
            }
            let cells = row["kind"] == "cells";
            if let Some(first) = batch.first() {
                if row["action"] != first["action"] || batch.len() >= if cells { 4 } else { 8 } {
                    break;
                }
                if cells && row["writerId"] != first["writerId"] {
                    break;
                }
            }
            if cells && !identities.insert(core_call("target", row.clone()).to_string()) {
                break;
            }
            batch.push(row.clone());
        }
        if batch.is_empty() {
            return Ok(batch);
        }
        let mut next = self.doc.clone();
        let ids: Vec<_> = batch.iter().map(|x| x["id"].clone()).collect();
        if batch[0]["kind"] == "cells" {
            for item in arr(&mut next["items"]) {
                if ids.contains(&item["id"]) {
                    if !item["writerId"].is_string() {
                        item["writerId"] = json!(self.writer);
                    }
                    item["probe"] = json!(true);
                }
            }
            let needs_status = batch
                .iter()
                .any(|x| x["probe"] == true || x["writerId"].is_string());
            if !needs_status {
                self.persist(next)?;
            }
            for item in &mut batch {
                if !item["writerId"].is_string() {
                    item["writerId"] = json!(self.writer);
                }
                item["probe"] = json!(needs_status);
            }
        }
        self.busy = ids;
        Ok(batch)
    }
    fn finish(&mut self, batch: &[V], response: &V) -> Res<()> {
        self.busy.clear();
        let mut next = self.doc.clone();
        let mut updates = vec![];
        let mut accepted = vec![];
        for (index, x) in batch.iter().enumerate() {
            let id = &x["id"];
            let mut answer = if response["ok"] != true {
                response.clone()
            } else if x["kind"] == "cells" {
                let mut r = response["data"]["results"][index].clone();
                if r["ok"] == true {
                    let check = core_call(
                        "receipt",
                        json!({"item":x,"result":r,"sent":x["payload"]["updates"]}),
                    );
                    if check == "conflict" {
                        r = err("WRITE_RECEIPT_CONFLICT", "Квитанция не совпадает с записью")
                    } else if check != "accepted" {
                        r = err("MISSING_WRITE_RECEIPT", "Ожидается подтверждение записи")
                    } else if r["supersededColumns"].is_array()
                        && r["applied"].as_object().is_none_or(|o| o.is_empty())
                    {
                        r["superseded"] = json!(true)
                    }
                }
                r
            } else {
                let row = list(&response["data"])
                    .iter()
                    .find(|row| row["id"] == *id)
                    .unwrap_or(&V::Null);
                let result = &row["result"];
                if result["ok"] == true {
                    let mut out = if result["data"].is_object() {
                        result["data"].clone()
                    } else {
                        json!({"value":result["data"]})
                    };
                    out["ok"] = json!(true);
                    out
                } else {
                    result.clone()
                }
            };
            if answer["ok"] == true {
                answer["serverConfirmed"] = json!(true);
                answer["writeId"] = id.clone();
                answer["version"] = response["version"].clone();
                answer["ts"] = response["ts"].clone();
                accepted.push(x);
                complete(&mut next, id);
            } else {
                let still = core_call("retry", json!({"items":next["items"],"item":x}));
                if still.is_null() {
                    complete(&mut next, id);
                    answer = json!({"ok":true,"superseded":true,"applied":{}});
                } else if let Some(item) = arr(&mut next["items"])
                    .iter_mut()
                    .find(|item| item["id"] == *id)
                {
                    if still.is_object() {
                        item["payload"]["updates"] = still;
                    }
                    let attempts = item["attempts"].as_u64().unwrap_or(0) + 1;
                    let code = answer["code"].as_str().unwrap_or("MISSING_REPLY");
                    let error = answer["error"]
                        .as_str()
                        .unwrap_or("Ответ Google не подтверждён");
                    let rule = core_call(
                        "failure",
                        json!({"error":error,"code":code,"attempts":attempts}),
                    );
                    item["attempts"] = json!(attempts);
                    item["lastError"] = json!(error);
                    item["lastErrorCode"] = json!(code);
                    item["blocked"] = rule["blocked"].clone();
                    item["nextAttemptAt"] = json!(now() + rule["delay"].as_u64().unwrap_or(60000));
                    answer = ack(item);
                }
            }
            updates.push((id.clone(), answer));
        }
        self.persist(next)?;
        for x in accepted {
            self.count += 1;
            self.confirmations.push(
                json!({"writeId":x["id"],"revision":self.count,"confirmedAt":now(),
                "action":x["action"],"target":target(x)}),
            );
            if self.confirmations.len() > 256 {
                self.confirmations.remove(0);
            }
        }
        for (id, a) in updates {
            self.reply(&id, a);
        }
        Ok(())
    }
}
pub struct Queue {
    pub book: Mutex<Book>,
    pub wake: Notify,
}
impl Queue {
    pub fn new(book: Book) -> Self {
        Self {
            book: Mutex::new(book),
            wake: Notify::new(),
        }
    }
    pub async fn write(&self, app: &AppHandle, action: &str, payload: V) -> V {
        let d = app.state::<Desktop>();
        let r = {
            let profile = d.profile.lock().unwrap();
            let mut book = self.book.lock().unwrap();
            if d.frozen.load(std::sync::atomic::Ordering::Acquire) {
                return err("WRITE_GATE_CLOSED", "Подождите завершения сохранения");
            }
            if payload
                .get("packScope")
                .is_some_and(|scope| s(scope) != profile.scope())
            {
                return err("PACK_SCOPE", "Подключение изменилось");
            }
            book.add(&profile.endpoint(), action, payload)
        };
        let (x, rx) = match r {
            Ok(pair) => pair,
            Err(e) => return err("WRITE_FAILED", &e),
        };
        self.wake.notify_one();
        d.broadcast(app);
        let delay = match action {
            "o1.updateCells" | "mcc.updateCells" => 180,
            "mcc.updateProfileName" => 2000,
            "pack.create" | "pack.mark" => 2500,
            "company.addRow" | "pass.updateCell" => 1500,
            _ => 500,
        };
        match tokio::time::timeout(Duration::from_millis(delay), rx).await {
            Ok(Ok(reply)) => reply,
            _ => {
                self.book.lock().unwrap().wait.remove(s(&x["id"]));
                ack(&x)
            }
        }
    }
}

// Persist counters before completing the write. A retry receives the same
// receipt and the event key survives restarts.
fn confirm_pack_activity(app: &AppHandle, batch: &[V], response: &V) -> Res<()> {
    if !matches!(s(&batch[0]["action"]), "pack.create" | "pack.mark") || response["ok"] != true {
        return Ok(());
    }
    let desktop = app.state::<Desktop>();
    let points = {
        let mut profile = desktop.profile.lock().unwrap();
        let mut changed = false;
        for x in batch {
            let Some(answer) = list(&response["data"])
                .iter()
                .find(|r| r["id"] == x["id"])
                .map(|r| &r["result"])
            else {
                continue;
            };
            if answer["ok"] != true {
                continue;
            }
            let p = &x["payload"];
            let (kind, key, count) = if x["action"] == "pack.create" {
                (
                    "Заготовки O1",
                    s(&p["id"]),
                    list(&answer["data"]["names"]).len(),
                )
            } else {
                (
                    "Заготовки Octo",
                    s(&p["name"]),
                    usize::from(answer["data"]["credited"] == true),
                )
            };
            let event = json!([x["endpointKey"], kind, key]).to_string();
            changed |= profile.pack_activity(&event, kind, count)?;
        }
        changed.then(|| profile.data["points"].clone())
    };
    if let Some(points) = points {
        crate::windows::all(app, "points-updated", &points);
    }
    Ok(())
}
async fn send(app: &AppHandle, batch: &[V]) -> V {
    let first = &batch[0];
    let d = app.state::<Desktop>();
    let action = s(&first["action"]);
    if first["kind"] != "cells" {
        let calls: Vec<_> = batch
            .iter()
            .map(|x| {
                let mut payload = x["payload"].clone();
                if action == "pack.mark" {
                    payload["operationId"] = json!(sproutg_core::wal::checksum(
                        &json!([
                            d.profile.lock().unwrap().data["sheetWriterId"],
                            x["id"],
                            x["createdAt"]
                        ])
                        .to_string()
                    ));
                }
                json!({"action":x["action"],"payload":payload,"id":x["id"]})
            })
            .collect();
        return d
            .cloud
            .call(app, json!({"type":"API_BATCH","calls":calls}), 55, true)
            .await;
    }
    let items: Vec<_> = batch
        .iter()
        .map(|x| {
            let mut p = x["payload"].clone();
            p["writeId"] = x["id"].clone();
            p["seq"] = x["seq"].clone();
            p
        })
        .collect();
    let mut payload = json!({"items":items,"writer":first["writerId"]});
    if first["probe"] == true {
        payload["scope"] = json!(action.split('.').next());
        let reply = d
            .cloud
            .call(
                app,
                json!({"type":"API_CALL","action":"sheets.writeStatus","payload":payload}),
                45,
                true,
            )
            .await;
        if reply["ok"] != true || reply["data"]["complete"] == true {
            return reply;
        }
        if reply["data"]["complete"] != false {
            return err("MISSING_WRITE_RECEIPT", "Не удалось проверить журнал");
        }
        payload.as_object_mut().unwrap().remove("scope");
    }
    d.cloud
        .call(
            app,
            json!({"type":"API_CALL","action":format!("{action}Batch"),"payload":payload}),
            180,
            true,
        )
        .await
}
pub async fn worker(app: AppHandle) {
    let d = app.state::<Desktop>();
    let mut delay = 0;
    loop {
        let next = if d.cloud.compatible() {
            let endpoint = d.profile.lock().unwrap().endpoint();
            let mut book = d.queue.book.lock().unwrap();
            match book.take(&endpoint) {
                Ok(items) => items,
                Err(e) => {
                    book.fault = e;
                    vec![]
                }
            }
        } else {
            vec![]
        };
        if next.is_empty() {
            let idle = d.queue.book.lock().unwrap().pending() == 0 || !d.cloud.compatible();
            tokio::select! {
                _=d.queue.wake.notified()=>{delay=35;}
                _=tokio::time::sleep(Duration::from_millis(if idle{60_000}else{700}))=>{}
            }
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                delay = 0
            }
            continue;
        }
        d.broadcast(&app);
        let mut result = send(&app, &next).await;
        if let Err(e) = confirm_pack_activity(&app, &next, &result) {
            result = err("PACK_STATS_WRITE", &e);
        }
        let _ = d.queue.book.lock().unwrap().finish(&next, &result);
        d.broadcast(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://script.google.com/macros/s/aaaaaaaaaaaaaaaaaaaa/exec";
    fn row(col: &str, val: &str) -> V {
        json!({"row":9,"identity":{"profileName":"Test","accountName":"06"},"updates":{(col):val}})
    }
    fn test(body: impl FnOnce(&mut Book, &Path)) {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        save(&dir.join(WAL), &mut empty()).unwrap();
        let mut book = Book::open(&dir, "sample".into()).unwrap();
        body(&mut book, &dir);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn pack_survives_restart_without_plaintext_credentials() {
        test(|b, dir| {
            let create = json!({"id":"b4c00a54-e04a-494a-a3d1-1b18bbcb803d","geo":["AZ","ME","MN","KG","HU","ME","MN","KG"],"repeat":4});
            let _ = b.add(URL, "pack.create", create.clone()).unwrap();
            let _ = b
                .add(URL, "o1.updateCells", row("F", "proxy-private-marker"))
                .unwrap();
            let _ = b
                .add(URL, "pack.mark", json!({"id":create["id"],"name":"sample"}))
                .unwrap();
            assert!(!fs::read_to_string(dir.join(WAL))
                .unwrap()
                .contains("proxy-private-marker"));
            let again = Book::open(dir, "sample".into()).unwrap();
            assert_eq!(again.pending(), 3);
            assert_eq!(again.doc["items"][0]["payload"], create);
            assert_eq!(
                again.doc["items"][1]["payload"]["updates"]["F"],
                "proxy-private-marker"
            );
        })
    }
    #[test]
    fn receipt_after_restart() {
        test(|b, dir| {
            let (x, _) = b.add(URL, "mcc.updateCells", row("X", "0,14")).unwrap();
            let batch = b.take(URL).unwrap();
            assert_eq!(batch[0]["probe"], false);
            assert_eq!(batch[0]["payload"]["updates"]["X"], "0.14");
            let mut again = Book::open(dir, "other".into()).unwrap();
            let batch = again.take(URL).unwrap();
            assert_eq!(batch[0]["writerId"], "sample");
            assert_eq!(batch[0]["probe"], true);
            again.finish(&batch,&json!({"ok":true,"data":{"results":[{"ok":true,"writeId":x["id"],"requestedRow":9,"row":20,"applied":{"X":"0.14"}}]}})).unwrap();
            assert_eq!(Book::open(dir, "sample".into()).unwrap().pending(), 0);
            assert_eq!(again.count, 1);
        })
    }
    #[test]
    fn coalesce_and_block_conflicts() {
        test(|b, dir| {
            let _ = b.add(URL, "mcc.updateCells", row("X", "2"));
            let (x, _) = b.add(URL, "mcc.updateCells", row("X", "3")).unwrap();
            assert_eq!(b.pending(), 1);
            assert!(b.take("other").unwrap().is_empty());
            let batch = b.take(URL).unwrap();
            b.finish(&batch,&json!({"ok":true,"data":{"results":[{"ok":true,"writeId":x["id"],"applied":{"X":"1.00"}}]}})).unwrap();
            let mut again = Book::open(dir, "sample".into()).unwrap();
            assert!(again.take(URL).unwrap().is_empty());
            assert_eq!(again.info(URL, "3.0.0", true)["blocked"], 1);
            assert_eq!(again.resolve(&V::Null, true).unwrap()["archived"], 1);
            assert_eq!(again.pending(), 0);
        })
    }
    #[test]
    fn damaged_journal_is_never_treated_as_empty() {
        test(|_, dir| {
            fs::write(dir.join(WAL), b"broken").unwrap();
            assert!(Book::open(dir, "sample".into()).is_err());
        });
    }
}
