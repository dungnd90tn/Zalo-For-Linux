#!/usr/bin/env python3
"""Check the built native binary using synthetic, automatically removed profiles."""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

SCHEMA_VERSION = 36

def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path(__file__).resolve().parents[2] / "rust-client/target/release/zalo-rust")
    parser.add_argument("--expect-live", action="store_true", help="require optional login/messaging features, while exercising only diagnostics and offline demo")
    parser.add_argument("--expect-signal-crypto", action="store_true", help="also require the personal E2EE engine to be compiled")
    args = parser.parse_args()
    expect_live = args.expect_live or args.expect_signal_crypto
    expected_features = (7 if expect_live else 0) | (24 if args.expect_signal_crypto else 0)
    binary = args.binary.resolve(strict=True)
    env = os.environ.copy()
    env.pop("DISPLAY", None)
    env.pop("WAYLAND_DISPLAY", None)
    with tempfile.TemporaryDirectory(prefix="zalo-release-smoke-") as directory:
        root = Path(directory)
        command = [str(binary), "--profile-root", str(root), "--profile", "release-smoke"]

        def run(*options, check=True):
            return subprocess.run(command + list(options), env=env, capture_output=True, text=True, check=check, timeout=15)

        run("--help")
        run("--version")
        doctor = json.loads(run("--doctor", "--debug-log").stdout)
        require(not any(root.iterdir()), "informational commands created profile files")
        log_path = root / "release-smoke/cache/diagnostics/native.log"
        require(Path(doctor["diagnostic_log_path"]).is_absolute() and Path(doctor["diagnostic_log_path"]) == log_path, "doctor did not report the selected profile's absolute log path")
        require(not any(doctor[name] for name in ("live_auth_available", "live_send_available", "history_import_available", "display_available")), "capability diagnostics falsely claim availability")
        require(not doctor["authenticated"] and not doctor["network_started"], "diagnostics activated a session or network")
        require(doctor["live_auth_compiled"] == doctor["live_messaging_compiled"] == expect_live, "binary feature configuration differs from the expected build")
        require(doctor["live_e2ee_compiled"] == args.expect_signal_crypto, "binary E2EE feature differs from the expected build")
        if not expect_live:
            unsupported = run("--live", check=False)
            require(unsupported.returncode != 0 and "does not include live login" in unsupported.stderr, "default binary accepted live mode")
            require(not any(root.iterdir()), "unsupported live mode created a profile")
        results = [json.loads(run("--demo", "--headless").stdout) for _ in range(2)]
        for result in results:
            require(result["mode"] == "offline-demo" and result["network_used"] is False and result["live_messages_sent"] == 0, "demo reports an unexpected live capability")
        require(results[0]["messages_loaded"] == results[1]["messages_loaded"] == 2, "restart duplicated or lost seeded messages")
        data = root / "release-smoke/data"
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, f"release did not initialize schema {SCHEMA_VERSION}")
            count, accounts = conn.execute("SELECT count(*), count(DISTINCT account_id) FROM messages").fetchone()
            threads = conn.execute("SELECT count(*) FROM conversations").fetchone()[0]
            originals = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require((count, accounts, threads) == (19, 1, 6), "repeated demo startup changed seeded message identity/count")
        require(len(originals) == 3, "legacy demo messages disappeared")
        # Schemas 35/36 version durable FILE JSON without rewriting source
        # eligibility or delivery states from schema 34 or 35.
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.execute("INSERT INTO file_forward_sources VALUES ('0','welcome','demo-1',NULL,0,'synthetic-old-proof')")
            for client, state, server in (("7001", "unknown", None), ("7002", "acknowledged", "9902"), ("7003", "accepted", "9903")):
                conn.execute("INSERT INTO file_forward_outbox(account_id,client_id,thread_id,source_thread_id,source_message_id,source_fingerprint,reference,created_at_ms,state,parameters,parameters_hash,file_id,media_metadata,server_id,server_ts) VALUES ('11',?,'d:33','d:22','9001','synthetic-old-fingerprint','{}',1700000000123,?,?,zeroblob(32),'old-upload-id','{}',?,1700000000999)", (client, state, b"synthetic-old-intent", server))
            sources = conn.execute("SELECT * FROM file_forward_sources ORDER BY rowid").fetchall()
            intents = conn.execute("SELECT * FROM file_forward_outbox ORDER BY rowid").fetchall()
        for previous_version in (35, 34):
            with sqlite3.connect(data / "messages.sqlite3") as conn:
                conn.execute(f"PRAGMA user_version={previous_version}")
            for _ in range(2):
                require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, f"schema {previous_version} upgrade lost demo history")
                with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
                    require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, f"profile did not upgrade from schema {previous_version}")
                    require(conn.execute("SELECT * FROM file_forward_sources ORDER BY rowid").fetchall() == sources, "format upgrade changed source eligibility")
                    require(conn.execute("SELECT * FROM file_forward_outbox ORDER BY rowid").fetchall() == intents, "format upgrade changed FILE delivery state or intent")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE file_forward_outbox; DROP TABLE file_forward_sources; PRAGMA user_version=33;")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 33 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 33")
            for table in ("file_forward_outbox", "file_forward_sources"):
                require(conn.execute(f"SELECT count(*) FROM {table}").fetchone()[0] == 0, "schema upgrade invented a file-forward intent or source proof")
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(preserved == originals, "file forwarding upgrade changed existing message contents")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE photo_forward_outbox; DROP TABLE photo_forward_sources; PRAGMA user_version=32;")
            conn.execute("INSERT INTO group_creation_guards VALUES ('11',zeroblob(32),zeroblob(32))")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 32 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 32")
            require(conn.execute("SELECT count(*) FROM photo_forward_outbox").fetchone()[0] == 0, "schema upgrade created an unintended photo forward")
            require(conn.execute("SELECT count(*) FROM photo_forward_sources").fetchone()[0] == 0, "schema upgrade invented photo forwarding eligibility")
            require(conn.execute("SELECT * FROM group_creation_guards").fetchall() == [("11", bytes(32), bytes(32))], "schema upgrade changed existing group creation guards")
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(preserved == originals, "photo forwarding upgrade changed existing message contents")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE group_creation_guards; PRAGMA user_version=31;")
            conn.execute("INSERT INTO poll_option_guards VALUES ('11','g:21',9,zeroblob(32))")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 31 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 31")
            require(conn.execute("SELECT count(*) FROM group_creation_guards").fetchone()[0] == 0, "schema upgrade created an unintended group mutation")
            require(conn.execute("SELECT * FROM poll_option_guards").fetchall() == [("11", "g:21", 9, bytes(32))], "schema upgrade changed existing poll option guards")
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(preserved == originals, "group creation upgrade changed existing message contents")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE poll_option_guards; PRAGMA user_version=30;")
            conn.execute("INSERT INTO poll_close_guards VALUES ('11','g:21',9)")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 30 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 30")
            require(conn.execute("SELECT count(*) FROM poll_option_guards").fetchone()[0] == 0, "schema upgrade created an unintended option mutation")
            require(conn.execute("SELECT * FROM poll_close_guards").fetchall() == [("11", "g:21", 9)], "schema upgrade changed existing close guards")
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(preserved == originals, "poll option upgrade changed existing message contents")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE poll_close_guards; PRAGMA user_version=29;")
            conn.execute("INSERT INTO poll_creation_guards VALUES ('11','g:21',zeroblob(32))")
            conn.execute("INSERT INTO poll_vote_guards VALUES ('11',8,'g:21','800',0)")
            conn.execute("INSERT INTO poll_vote_changes VALUES ('11',9,'g:21','801',zeroblob(32))")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 29 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 29")
            require(conn.execute("SELECT count(*) FROM poll_close_guards").fetchone()[0] == 0, "schema upgrade created an unintended poll close guard")
            require(conn.execute("SELECT * FROM poll_creation_guards").fetchall() == [("11", "g:21", bytes(32))], "schema upgrade changed the existing poll creation guard")
            require(conn.execute("SELECT * FROM poll_vote_guards").fetchall() == [("11", 8, "g:21", "800", 0)], "schema upgrade changed the existing vote guard")
            require(conn.execute("SELECT * FROM poll_vote_changes").fetchall() == [("11", 9, "g:21", "801", bytes(32))], "schema upgrade changed the existing vote change guard")
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(preserved == originals, "poll close upgrade changed existing message contents")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE poll_creation_guards; DELETE FROM poll_vote_guards WHERE account_id='11' AND poll_id=8; PRAGMA user_version=28;")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 28 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 28")
            require(conn.execute("SELECT count(*) FROM poll_creation_guards").fetchone()[0] == 0, "schema upgrade created an unintended poll creation guard")
            require(conn.execute("SELECT * FROM poll_vote_changes").fetchall() == [("11", 9, "g:21", "801", bytes(32))], "schema upgrade changed the existing vote change guard")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE poll_vote_changes; PRAGMA user_version=27;")
            conn.execute("INSERT INTO poll_vote_guards VALUES ('11',9,'g:21','801',1)")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 27 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 27")
            require(conn.execute("SELECT count(*) FROM poll_vote_changes").fetchone()[0] == 0, "schema upgrade created an unintended vote change")
            require(conn.execute("SELECT * FROM poll_vote_guards").fetchall() == [("11", 9, "g:21", "801", 1)], "schema upgrade changed the existing vote guard")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.executescript("DROP TABLE message_expirations; DROP TABLE outgoing_expirations; PRAGMA user_version=26;")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 26 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 26")
            require(conn.execute("SELECT count(*) FROM message_expirations").fetchone()[0] == 0, "schema upgrade assigned deadlines to existing messages")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.execute("PRAGMA user_version=25")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 25 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 25")
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(preserved == originals, "mention compatibility upgrade changed existing history")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.execute("DROP TABLE poll_vote_guards")
            conn.execute("PRAGMA user_version=24")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 2, "schema 24 upgrade lost demo history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 24")
            guard_count = conn.execute("SELECT count(*) FROM poll_vote_guards").fetchone()[0]
            preserved = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
        require(guard_count == 0 and preserved == originals, "poll vote upgrade changed existing history or created vote guards")
        # Recreate schema 19 without the new pin ledger and retain a local
        # message to detect data loss during the upgrade.
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.execute("DROP TABLE group_pin_intent")
            conn.execute("PRAGMA user_version=19")
            conn.execute("DELETE FROM messages WHERE thread_id NOT IN ('welcome','architecture')")
            conn.execute("DELETE FROM conversations WHERE thread_id NOT IN ('welcome','architecture')")
            conn.execute("INSERT INTO messages(account_id,thread_id,message_id,sender,body,sent_at_ms) VALUES ('0','welcome','qa-legacy-preserved','Local smoke','Existing local history',1700000000002)")
        for _ in range(2):
            require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 3, "legacy local history was not loaded after upgrade")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 19")
            pin_ledger = conn.execute("SELECT name FROM sqlite_master WHERE type='table' AND name='group_pin_intent'").fetchone()
            require(pin_ledger == ("group_pin_intent",), "upgrade did not create the pin ledger")
            upgraded_count = conn.execute("SELECT count(*) FROM messages").fetchone()[0]
            upgraded_threads = conn.execute("SELECT count(*) FROM conversations").fetchone()[0]
            upgraded_originals = conn.execute("SELECT * FROM messages WHERE message_id IN ('demo-1','demo-2','demo-3') ORDER BY message_id").fetchall()
            local_history = conn.execute("SELECT body FROM messages WHERE account_id='0' AND thread_id='welcome' AND message_id='qa-legacy-preserved'").fetchall()
        require((upgraded_count, upgraded_threads) == (20, 6), "legacy upgrade was not additive and idempotent")
        require(upgraded_originals == originals and local_history == [("Existing local history",)], "legacy upgrade changed existing message contents")
        with sqlite3.connect(data / "messages.sqlite3") as conn:
            conn.execute("PRAGMA user_version=20")
            conn.execute("DELETE FROM store_markers WHERE name='media_photo_album_v1'")
        require(json.loads(run("--demo", "--headless").stdout)["messages_loaded"] == 3, "schema 20 upgrade lost local history")
        with sqlite3.connect(f"file:{data / 'messages.sqlite3'}?mode=ro", uri=True) as conn:
            require(conn.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION, "profile did not upgrade from schema 20")
            require(conn.execute("SELECT 1 FROM store_markers WHERE name='media_photo_album_v1'").fetchone() == (1,), "album projection migration was not recorded")
        with (data / ".profile.lock").open("r+") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            refused = run("--demo", "--headless", check=False)
            require(refused.returncode != 0 and "already in use" in refused.stderr, "second process did not refuse the profile lock")
        require((data.stat().st_mode & 0o777) == 0o700, "profile data directory is not private")
        require(((data / ".account-owner.json").stat().st_mode & 0o777) == 0o600, "account owner marker is not private")
        require((log_path.parent.stat().st_mode & 0o777) == 0o700, "diagnostic directory is not private")
        slots = list(log_path.parent.iterdir())
        require(1 <= len(slots) <= 4 and all(path.name in {"native.log", "native.log.1", "native.log.2", "native.log.3"} for path in slots), "unexpected diagnostic rotation files")
        events = []
        allowed_fields = {"ts_ms", "kind", "stage", "reason", "http_status", "server_code", "server_code_out_of_range", "bytes", "command", "command_id", "subcommand", "encryption", "error_code_type", "data_type", "field_type", "field_bytes", "message_kind", "storage_operation", "storage_failure", "sqlite_code", "storage_mismatch_mask", "directory_stage", "directory_category", "preview_field", "build"}
        for path in slots:
            require(path.is_file() and not path.is_symlink() and (path.stat().st_mode & 0o777) == 0o600, "diagnostic slot is not a private regular file")
            require(path.stat().st_size <= 256 * 1024, "diagnostic slot exceeds rotation budget")
            for line in path.read_text().splitlines():
                event = json.loads(line)
                require(set(event) <= allowed_fields and {"ts_ms", "kind", "stage", "reason"} <= set(event), "diagnostic record exposes unstructured fields")
                events.append(event)
        startup = [event for event in events if event["kind"] == "lifecycle" and event["stage"] == "startup"]
        require(startup and any(event["stage"] == "shutdown" for event in events), "normal process did not log its lifecycle")
        expected_build = {"version", "features", "executable_bytes", "executable_mtime_s", "executable_sha256"}
        executable_hash = hashlib.sha256()
        with binary.open("rb") as executable:
            for chunk in iter(lambda: executable.read(1024 * 1024), b""):
                executable_hash.update(chunk)
        digest = executable_hash.hexdigest()
        require(all(set(event["build"]) == expected_build and event["build"]["executable_bytes"] == binary.stat().st_size and event["build"]["executable_sha256"] == digest and event["build"]["features"] == expected_features for event in startup), "diagnostic executable identity does not match the actual build")
        require(all("Existing local history" not in path.read_text() for path in slots), "diagnostics leaked synthetic message contents")
        # Verify main's fallback, not merely the logger's refusal of unsafe paths.
        # The sentinel contains no account data and must never be replaced.
        log_path.parent.rename(log_path.parent.with_name("diagnostics-preserved"))
        sentinel = b"qa-path-must-remain-untouched"
        log_path.parent.write_bytes(sentinel)
        unavailable = run("--demo", "--headless")
        require(json.loads(unavailable.stdout)["network_used"] is False, "unavailable logging prevented local operation")
        require("Diagnostic log unavailable: private path or I/O failure. Intended log: " + str(log_path) in unavailable.stderr, "unavailable logging did not report its fixed warning and intended path")
        require(log_path.parent.read_bytes() == sentinel and sentinel.decode() not in unavailable.stderr, "logger fallback exposed or changed the obstructing path contents")
        print(json.dumps({"binary_bytes": binary.stat().st_size, "live_features_compiled": expect_live, "live_e2ee_compiled": args.expect_signal_crypto, "informational_commands_no_writes": True, "diagnostic_log_path_absolute": True, "diagnostic_lifecycle_and_build_identity": True, "diagnostic_files_private_and_bounded": True, "diagnostic_failure_keeps_local_app_usable": True, "schema_version": SCHEMA_VERSION, "restart_idempotent": True, "seeded_messages": count, "conversations": threads, "legacy_upgrade_preserved_originals_and_local_history": True, "external_lock_refused": True, "profile_permissions_private": True, "network_used": False}))


if __name__ == "__main__":
    main()
