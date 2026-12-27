// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! A scriptable fake restic for the key-flow tests: it keeps the repository's keys in a JSON
//! state file, answers `key list`, `key add`, `snapshots` and `key remove` like restic (exit 12
//! for a password no key has, `current` for the key that opened, `--key-hint` tried first) and
//! logs every call with its argv and `RESTIC_*` environment. Failures are injected per command.

use kestic_core::clock::FakeClock;
use kestic_core::keys::files::KeyRuntimeDir;
use kestic_core::keys::flow::{KeyFlow, KeyFlowDeps, KeyFlowLimits};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::provider::ResolvedRestic;
use kestic_core::secrets::{FileSecretStore, SecretError, SecretKind, SecretStore, SecretValue};
use kestic_test_support::tools::write_executable;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The password of the Alltags key, new for every test process.
pub static STORED: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(kestic_test_support::password::strong_password);
/// The Alltags key of every rig.
pub fn id(n: u32) -> String {
    format!("{n:02}").repeat(32)
}

const FAKE: &str = r#"#!/usr/bin/env python3
import json, os, sys, time, signal, subprocess
STATE = os.environ["KESTIC_FAKE_STATE"]
def load():
    with open(STATE) as f:
        return json.load(f)
def save(s):
    tmp = STATE + ".tmp"
    with open(tmp, "w") as f:
        json.dump(s, f)
    os.replace(tmp, STATE)
argv = sys.argv[1:]
opts, words, i = {}, [], 0
while i < len(argv):
    a = argv[i]
    if a in ("-r", "-o", "--password-file", "--key-hint", "--new-password-file", "--latest"):
        opts[a] = argv[i + 1]; i += 2; continue
    if a.startswith("--"):
        opts[a] = True; i += 1; continue
    words.append(a); i += 1
cmd = " ".join(words[:2]) if words[:1] == ["key"] else (words[0] if words else "")
s = load()
env = {k: v for k, v in os.environ.items() if k.startswith("RESTIC_")}
inj = None
for item in s.get("inject", {}).get(cmd, []):
    if "hint" in item and item["hint"] != opts.get("--key-hint"):
        continue
    if item.get("times", 1) <= 0:
        continue
    if item.get("skip", 0) > 0:
        item["skip"] -= 1
        continue
    item["times"] = item.get("times", 1) - 1
    inj = item
    break
save(s)
with open(s["log"], "a") as f:
    f.write(json.dumps({"cmd": cmd, "argv": argv, "env": env, "pid": os.getpid(), "t": time.time(), "event": "start"}) + "\n")
def finish(code, out="", err=""):
    sys.stdout.write(out); sys.stderr.write(err)
    with open(s["log"], "a") as f:
        f.write(json.dumps({"cmd": cmd, "pid": os.getpid(), "t": time.time(), "event": "end", "exit": code}) + "\n")
    sys.exit(code)
if inj and inj.get("linger"):
    # A helper in its own session that keeps restic's stdout and stderr open after restic ends.
    subprocess.Popen(["sleep", str(inj["linger"])], start_new_session=True)
def write_atomic(path, text):
    tmp = f"{path}.{os.getpid()}.tmp"
    with open(tmp, "w") as f:
        f.write(text)
    os.replace(tmp, path)
if inj and inj.get("hang"):
    if inj.get("ignore_term"):
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        child = subprocess.Popen(["sleep", str(inj["hang"])])
        if "childfile" in inj:
            write_atomic(inj["childfile"], str(child.pid))
    if "pidfile" in inj:
        write_atomic(inj["pidfile"], str(os.getpid()))
    time.sleep(inj["hang"])
def password():
    if "--password-file" in opts:
        return open(opts["--password-file"], "rb").read().decode()
    c = os.environ.get("RESTIC_PASSWORD_COMMAND")
    if c:
        return subprocess.run(c, shell=True, capture_output=True).stdout.decode()
    return None
pw = password()
s = load()
def opening():
    matching = [k for k in s["keys"] if k["password"] == pw]
    for k in matching:
        if k["id"] == opts.get("--key-hint"):
            return k
    return matching[0] if matching else None
cur = opening()
if inj and "exit" in inj and not inj.get("store"):
    finish(inj["exit"], inj.get("stdout", ""), inj.get("stderr", "injected failure\n"))
if cur is None:
    out = '{"message_type":"exit_error","code":12,"message":"wrong password"}' if "--json" in opts else ""
    finish(12, out, "Fatal: wrong password or no key found\n")
if cmd == "key list":
    if inj and "stdout" in inj:
        finish(0, inj["stdout"])
    out = [{"current": k["id"] == cur["id"], "id": k["id"], "userName": k["user"],
            "hostName": k["host"], "created": k["created"]} for k in s["keys"]]
    finish(0, json.dumps(out))
if cmd == "key add":
    newpw = open(opts["--new-password-file"], "rb").read().decode()
    n = s.get("next", 10)
    kid = None
    for _ in range(inj.get("copies", 1) if inj else 1):
        kid = ("%02d" % n) * 32
        stored = "not the new password" if inj and inj.get("mangle") else newpw
        s["keys"].append({"id": kid, "password": stored, "user": "kestic", "host": "box",
                          "created": "2026-11-27 12:%02d:00" % (n % 60)})
        n += 1
    if inj and inj.get("foreign"):
        s["keys"].append({"id": ("%02d" % n) * 32, "password": "another computer", "user": "other",
                          "host": "far", "created": "2026-11-27 13:00:00"})
        n += 1
    s["next"] = n
    save(s)
    if inj and "lock" in inj:
        os.chmod(inj["lock"], 0o500)
    if inj and "exit" in inj:
        finish(inj["exit"], "", "injected failure after storing\n")
    finish(0, "saved new key with ID %s\n" % kid)
if cmd == "snapshots":
    finish(0, "[]")
if cmd == "key remove":
    target = words[2]
    if target == cur["id"]:
        finish(1, "", "refusing to remove key currently used to access repository\n")
    gone = [target] + ([inj["also_remove"]] if inj and "also_remove" in inj else [])
    s["keys"] = [k for k in s["keys"] if k["id"] not in gone]
    save(s)
    finish(0, "removed key %s\n" % target)
finish(1, "", "unknown command\n")
"#;

/// One call of the fake.
#[derive(Debug, Clone)]
pub struct Call {
    pub cmd: String,
    pub argv: Vec<String>,
    pub env: serde_json::Map<String, Value>,
}

pub struct FakeRig {
    pub dir: tempfile::TempDir,
    pub resolved: ResolvedRestic,
    pub helper: PathBuf,
    pub store: FileSecretStore,
    pub clock: FakeClock,
    pub state: PathBuf,
    pub log: PathBuf,
    pub runtime: PathBuf,
    pub destination: Destination,
}

/// Writes the `kestic secret get` stand-in: prints the stored password of the file store.
fn write_helper(dir: &Path, secrets: &Path) -> PathBuf {
    let path = dir.join("kestic-helper");
    write_executable(
        &path,
        &format!(
            r#"#!/usr/bin/env python3
import sys, pathlib
target, kind = sys.argv[3], (sys.argv[4] if len(sys.argv) > 4 else "repo")
for line in pathlib.Path({secrets:?}).read_text().splitlines():
    key, _, value = line.partition("=")
    if key == target + ":" + kind:
        sys.stdout.write(bytes.fromhex(value).decode()); sys.exit(0)
sys.exit(1)
"#,
            secrets = secrets.to_string_lossy()
        ),
    );
    path
}

impl FakeRig {
    /// A destination whose repository has the Alltags key `id(1)` (password [`STORED`], stored)
    /// and the given further keys `(id, password, user, host, created)`.
    pub fn new(extra: &[(&str, &str, &str, &str, &str)]) -> Self {
        let dir = kestic_test_support::tools::short_tempdir("kestic-keyflow");
        let fake = dir.path().join("restic");
        write_executable(&fake, FAKE);
        let runtime = dir.path().join("run");
        fs::create_dir(&runtime).expect("runtime dir");
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).expect("chmod");
        let secrets = dir.path().join("secrets.hex");
        let store = FileSecretStore::new(&secrets);
        let destination = Destination::new(
            "fake",
            DestinationKind::Local {
                path: dir.path().join("repo"),
            },
        )
        .expect("destination");
        store
            .set_secret(
                &destination.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(STORED.as_str()),
            )
            .expect("store password");
        let mut keys = vec![
            json!({"id": id(1), "password": STORED.as_str(), "user": "kestic",
            "host": "box", "created": "2026-11-01 10:00:00"}),
        ];
        for (key_id, password, user, host, created) in extra {
            keys.push(
                json!({"id": key_id, "password": password, "user": user, "host": host,
                "created": created}),
            );
        }
        let state = dir.path().join("state.json");
        let log = dir.path().join("calls.log");
        fs::write(&log, b"").expect("log");
        fs::write(
            &state,
            serde_json::to_vec(&json!({"keys": keys, "log": log, "inject": {}})).expect("json"),
        )
        .expect("state");
        // The wrapper passes the state path, so the test process needs no environment change.
        write_executable(
            &dir.path().join("restic-wrapper"),
            &format!(
                "#!/bin/sh\nKESTIC_FAKE_STATE={} exec {} \"$@\"\n",
                state.to_string_lossy(),
                fake.to_string_lossy()
            ),
        );
        Self {
            resolved: ResolvedRestic {
                binary: dir.path().join("restic-wrapper"),
                version: semver::Version::new(0, 18, 0),
            },
            helper: write_helper(dir.path(), &secrets),
            store,
            clock: FakeClock::new(time::macros::datetime!(2026-11-27 12:00 UTC)),
            state,
            log,
            runtime,
            destination,
            dir,
        }
    }

    pub fn deps(&self, limits: KeyFlowLimits) -> KeyFlowDeps<'_> {
        KeyFlowDeps {
            resolved: &self.resolved,
            kestic_binary: &self.helper,
            secret_store: &self.store,
            clock: &self.clock,
            cache_dir: None,
            runtime_dir: KeyRuntimeDir::open(Some(self.runtime.as_os_str())).expect("runtime"),
            limits,
            ssh_config: None,
        }
    }

    pub fn flow(&self) -> KeyFlow<'_> {
        KeyFlow::new(self.deps(KeyFlowLimits::default()), &self.destination).expect("flow")
    }

    pub fn flow_with_store<'a>(&'a self, store: &'a dyn SecretStore) -> KeyFlow<'a> {
        let mut deps = self.deps(KeyFlowLimits::default());
        deps.secret_store = store;
        KeyFlow::new(deps, &self.destination).expect("flow")
    }

    fn read_state(&self) -> Value {
        serde_json::from_slice(&fs::read(&self.state).expect("state")).expect("state json")
    }

    /// Queues an injection for `cmd` (`key list`, `key add`, `snapshots`, `key remove`).
    pub fn inject(&self, cmd: &str, item: Value) {
        let mut state = self.read_state();
        let queue = state["inject"]
            .as_object_mut()
            .expect("inject")
            .entry(cmd)
            .or_insert_with(|| json!([]));
        queue.as_array_mut().expect("queue").push(item);
        fs::write(&self.state, serde_json::to_vec(&state).expect("json")).expect("state");
    }

    /// IDs of the keys the repository has now.
    pub fn key_ids(&self) -> Vec<String> {
        self.read_state()["keys"]
            .as_array()
            .expect("keys")
            .iter()
            .map(|k| k["id"].as_str().expect("id").to_owned())
            .collect()
    }

    /// The started calls, in order.
    pub fn calls(&self) -> Vec<Call> {
        fs::read_to_string(&self.log)
            .expect("log")
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == "start")
            .map(|v| Call {
                cmd: v["cmd"].as_str().unwrap_or_default().to_owned(),
                argv: v["argv"].as_array().map_or_else(Vec::new, |a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                }),
                env: v["env"].as_object().cloned().unwrap_or_default(),
            })
            .collect()
    }

    pub fn count(&self, cmd: &str) -> usize {
        self.calls().iter().filter(|c| c.cmd == cmd).count()
    }

    /// Files left in the password directory.
    pub fn password_files(&self) -> Vec<PathBuf> {
        fs::read_dir(self.runtime.join("kestic/pw"))
            .map_or_else(|_| Vec::new(), |d| d.flatten().map(|e| e.path()).collect())
    }

    /// The folder of the flow records.
    pub fn flows_dir(&self) -> PathBuf {
        self.runtime.join("kestic/key-flows")
    }

    /// The key the flow record of this destination names, if any.
    pub fn record_new_id(&self) -> Option<String> {
        let path = self
            .flows_dir()
            .join(format!("key-flow-{}.json", self.destination.id.as_str()));
        let record: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        record["new_id"].as_str().map(str::to_owned)
    }

    pub fn record_exists(&self) -> bool {
        self.runtime
            .join(format!(
                "kestic/key-flows/key-flow-{}.json",
                self.destination.id.as_str()
            ))
            .exists()
    }
}

pub fn secret(s: &str) -> SecretText {
    SecretText::from_string(s.to_owned())
}

/// A secret store whose failure mode is chosen per test.
pub struct OddStore {
    pub mode: &'static str,
    pub value: Mutex<Option<Vec<u8>>>,
}

impl OddStore {
    pub fn with_stored(mode: &'static str) -> Self {
        Self {
            mode,
            value: Mutex::new(Some(STORED.as_bytes().to_vec())),
        }
    }
}

impl SecretStore for OddStore {
    fn set_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
        v: &SecretValue,
    ) -> Result<(), SecretError> {
        match self.mode {
            "ignores_set" => Ok(()),
            "set_fails_after_write" => {
                *self.value.lock().expect("lock") = Some(v.as_bytes().to_vec());
                Err(SecretError::LockedOrPromptRequired("locked".into()))
            }
            "locked_set" => Err(SecretError::LockedOrPromptRequired("locked".into())),
            _ => {
                let mut bytes = v.as_bytes().to_vec();
                if self.mode == "adds_newline" {
                    bytes.push(b'\n');
                }
                *self.value.lock().expect("lock") = Some(bytes);
                Ok(())
            }
        }
    }

    fn get_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        match self.mode {
            "returns_none" => Ok(None),
            "locked_get"
                if self.value.lock().expect("lock").as_deref() != Some(STORED.as_bytes()) =>
            {
                Err(SecretError::LockedOrPromptRequired("locked".into()))
            }
            _ => Ok(self
                .value
                .lock()
                .expect("lock")
                .clone()
                .map(SecretValue::from_bytes)),
        }
    }

    fn delete_secret(&self, _: &DestinationId, _: &SecretKind) -> Result<(), SecretError> {
        Ok(())
    }
}
