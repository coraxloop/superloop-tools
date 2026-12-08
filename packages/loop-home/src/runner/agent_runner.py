"""Tool-free Codex call, entered as the registered loop, never as its worker."""

import ctypes
import errno
import json
import hashlib
import os
import selectors
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import stat

RESULT = None
EVIDENCE = {}
STDERR_TAIL_BYTES = 4096
STDERR_FIRST_LINE_BYTES = 1024
STARTUP_NOTICE_LIMIT = 8


class StderrTail:
    def __init__(self):
        self.data = bytearray()
        self.total = 0
        self.first = bytearray()
        self.first_done = False

    def append(self, chunk):
        if not self.first_done:
            line = chunk.split(b'\n', 1)[0]
            self.first.extend(line[:STDERR_FIRST_LINE_BYTES - len(self.first)])
            self.first_done = b'\n' in chunk or len(self.first) == STDERR_FIRST_LINE_BYTES
        self.total += len(chunk)
        self.data.extend(chunk)
        del self.data[:-STDERR_TAIL_BYTES]

    def first_line(self):
        text = self.first.decode('utf-8', 'replace').split('\r', 1)[0]
        return text.encode('utf-8')[:STDERR_FIRST_LINE_BYTES].decode('utf-8', 'ignore')

    def text(self):
        offset = 0
        while True:
            dropped = self.total - len(self.data) + offset
            if dropped and offset < len(self.data) and self.data[offset] & 0xc0 == 0x80:
                offset += 1
                continue
            text = self.data[offset:].decode('utf-8', 'replace')
            marker = f'[stderr cut: {dropped} bytes dropped]\n' if dropped else ''
            if len((marker + text).encode('utf-8')) <= STDERR_TAIL_BYTES:
                return marker + text
            offset += 1


class Cancelled(Exception):
    pass


def cancel(_signum, _frame):
    # A parent-death signal can follow the stop that first cancelled this run.
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    raise Cancelled()


def emit(value):
    global RESULT
    RESULT = value


def stream_class(data, complete=True):
    """Classify bounded bytes without retaining their contents as evidence."""
    if not complete:
        return "truncated"
    if not data:
        return "empty"
    try:
        events = [json.loads(line) for line in data.splitlines()]
    except (ValueError, UnicodeError):
        return "non-jsonl"
    if any(not isinstance(event, dict) for event in events):
        return "jsonl-non-object"
    if any(event.get("type") == "item.completed"
           and isinstance(event.get("item"), dict)
           and event["item"].get("type") == "agent_message" for event in events):
        return "jsonl-agent-message"
    if any(set(event) == {"verdict", "scope", "reason"} for event in events):
        return "verdict-object"
    return "jsonl-object"


def plain_stderr(data):
    """A JSON object, array or string may carry an answer in a mixed stream."""
    for line in data.splitlines():
        try:
            value = json.loads(line)
        except (ValueError, UnicodeError):
            continue
        if isinstance(value, (dict, list, str)):
            return False
    return True


def drain_stderr(fd, tail, deadline):
    """Drain a nonblocking pipe without treating an open empty pipe as EOF."""
    while time.monotonic() < deadline:
        try:
            chunk = os.read(fd, 8192)
        except BlockingIOError:
            return False, False
        if not chunk:
            return True, False
        tail.append(chunk)
    return False, True


def refusal_stderr(status, tail, eof, cut):
    """Only a complete plain stream is safe on an invalid-output refusal."""
    complete = tail.total == len(tail.data)
    suppress = (status == "invalid-output"
                and (not eof or cut or not complete or not plain_stderr(bytes(tail.data))))
    return ("", "") if suppress else (tail.text(), tail.first_line())


def observed_item_kind(value):
    """Keep only a short ASCII item identifier, never a vendor text field."""
    if (isinstance(value, str) and 1 <= len(value) <= 48
            and 'a' <= value[0] <= 'z'
            and all(('a' <= char <= 'z') or ('0' <= char <= '9') or char == '_'
                    for char in value)):
        return value
    return "invalid-kind"


def parse_answer(output, evidence):
    """Read Codex exec --json events; diagnostics contain no vendor text."""
    messages = []
    observed_model = None
    evidence["parse_class"] = "empty" if not output else "malformed-jsonl"
    evidence["message_count"] = 0
    evidence["completed_turns"] = 0
    evidence["failed_turns"] = 0
    evidence["error_events"] = 0
    evidence["startup_notice_count"] = 0
    turn_started = False
    for event_index, line in enumerate(output.splitlines(), 1):
        evidence["parse_class"] = "malformed-jsonl"
        event = json.loads(line)
        evidence["parse_class"] = "non-object-event"
        if not isinstance(event, dict):
            raise ValueError("event object required")
        event_type = event.get("type")
        if event_type in ("turn.started", "turn.completed", "turn.failed"):
            turn_started = True
        if event_type == "turn.completed":
            evidence["completed_turns"] += 1
        elif event_type == "turn.failed":
            evidence["failed_turns"] += 1
        elif event_type == "error":
            evidence["error_events"] += 1
        # A configured model is not an observation; ordinary CLI events may
        # contain no response model, in which case it remains null.
        if event.get("type") == "response.completed":
            evidence["parse_class"] = "invalid-model-metadata"
            response = event.get("response")
            if not isinstance(response, dict):
                raise ValueError("response metadata object required")
            reported = response.get("model")
            if reported is not None:
                if (not isinstance(reported, str) or not reported.strip()
                        or len(reported.encode("utf-8")) > 256):
                    raise ValueError("invalid response model identifier")
                if observed_model is not None and observed_model != reported:
                    raise ValueError("conflicting response model identifiers")
                observed_model = reported
        evidence["parse_class"] = "invalid-item"
        item = event.get("item", {})
        if not isinstance(item, dict):
            raise ValueError("item object required")
        item_type = item.get("type")
        startup_notice = (event_type == "item.completed" and item_type == "error"
                          and not turn_started)
        if item_type in ("agent_message", "reasoning"):
            turn_started = True
        if event_type == "item.completed" and item_type == "agent_message":
            messages.append(item.get("text"))
            evidence["message_count"] = len(messages)
        evidence["parse_class"] = "unexpected-item"
        if item and item_type not in ("agent_message", "reasoning"):
            if startup_notice and evidence["startup_notice_count"] < STARTUP_NOTICE_LIMIT:
                evidence["startup_notice_count"] += 1
                continue
            if startup_notice:
                evidence["parse_class"] = "startup-notice-limit"
            evidence["unexpected_item"] = {
                "kind": observed_item_kind(item_type),
                "event": event_type if event_type in (
                    "item.started", "item.updated", "item.completed") else "other",
                "line": event_index,
            }
            raise ValueError("unexpected tool event")
    if evidence["failed_turns"] and messages:
        evidence["parse_class"] = "failed-turn"
        raise ValueError("failed turn cannot supply a verdict")
    evidence["parse_class"] = (
        ("empty" if not output else "no-message") if not messages else "multiple-messages")
    if len(messages) != 1:
        raise ValueError("one final message required")
    evidence["parse_class"] = "non-text-message"
    if not isinstance(messages[0], str):
        raise ValueError("text message required")
    evidence["parse_class"] = "invalid-text-encoding"
    evidence["message_bytes"] = len(messages[0].encode("utf-8"))
    evidence["parse_class"] = "message"
    return messages[0], observed_model


def usage_record(output, vendor_code, started, interrupted=False):
    """Vendor accounting is independent of answer parsing and wrapper cleanup."""
    result = {"status": "not-started" if not started else "unknown",
              "reason": "not-started" if not started else "missing-usage",
              "turns": 0, "input_tokens": None, "cached_input_tokens": None,
              "output_tokens": None}
    if not started:
        return result
    if len(output) > 65536:
        result["reason"] = "stream-cut"
        return result
    totals = [0, 0, 0]
    malformed = False
    failed = False
    keys = ("input_tokens", "cached_input_tokens", "cache_write_input_tokens",
            "output_tokens", "reasoning_output_tokens")
    for line in output.splitlines():
        try:
            event = json.loads(line)
            if not isinstance(event, dict):
                raise ValueError("event shape")
            if event.get("type") in ("turn.failed", "error"):
                failed = True
            if event.get("type") != "turn.completed":
                continue
            usage = event.get("usage")
            if (not isinstance(usage, dict)
                    or any(type(usage.get(key)) is not int
                           or not 0 <= usage[key] <= 18446744073709551615 for key in keys)
                    or usage["cached_input_tokens"] > usage["input_tokens"]
                    or usage["cache_write_input_tokens"] > usage["input_tokens"]
                    or usage["reasoning_output_tokens"] > usage["output_tokens"]):
                raise ValueError("usage shape")
            values = [usage["input_tokens"], usage["cached_input_tokens"], usage["output_tokens"]]
            combined = [a + b for a, b in zip(totals, values)]
            if any(value > 18446744073709551615 for value in combined):
                result["reason"] = "counter-overflow"
                return result
            totals = combined
            result["turns"] += 1
        except (ValueError, UnicodeError):
            malformed = True
            break
    if failed or (vendor_code is not None and vendor_code != 0):
        result["reason"] = "vendor-failure"
        return result
    if result["turns"]:
        result.update(zip(("input_tokens", "cached_input_tokens", "output_tokens"), totals))
        result["status"] = "partial" if malformed or interrupted or vendor_code is None else "complete"
        result["reason"] = ("malformed-event" if malformed else "interrupted"
                            if interrupted or vendor_code is None else "complete")
    elif malformed:
        result["reason"] = "malformed-event"
    elif interrupted:
        result["reason"] = "interrupted"
    return result


def main():
    EVIDENCE["usage"] = usage_record(b"", None, False)
    signal.signal(signal.SIGTERM, cancel)
    parent = os.getppid()
    if ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGTERM, 0, 0, 0) != 0:
        emit({"service_status": "failure", "reason": "door-agent-parent-watch"})
        return
    if os.getppid() != parent:
        raise Cancelled()
    started = time.monotonic()
    program, model, effort, budget, rubric_path, deadline, loop_name, expected_uid = sys.argv[1:]
    expected_uid = int(expected_uid)
    remaining = min(int(budget) / 1000, float(deadline) - time.time())
    end = started + remaining - 2.0
    if remaining <= 2.0:
        emit({"service_status": "timeout", "reason": "door-agent-no-budget"})
        return
    prompt = sys.stdin.buffer.read(262145)
    if len(prompt) > 262144:
        emit({"service_status": "failure", "reason": "door-agent-input-limit"})
        return
    document = json.loads(prompt)
    try:
        if os.geteuid() != expected_uid or os.getuid() != expected_uid:
            raise RubricFailure("entry-uid", rubric_path)
        if rubric_path == "snapshot-input":
            # The direct adapter has pinned the owner snapshot and checked this
            # source digest. This argv-selected transport never reads request text.
            text = document["reviewed_rubric"]
            if not isinstance(text, str) or not text.strip() or len(text.encode("utf-8")) > 65536:
                raise RubricFailure("snapshot-input", rubric_path)
            rubric_digest = hashlib.sha256(text.encode("utf-8")).hexdigest()
        else:
            text, rubric_digest = read_rubric(rubric_path, expected_uid)
    except RubricFailure as error:
        EVIDENCE["rubric_failure"] = error.evidence
        emit({"service_status": "failure", "reason": "door-rubric-unavailable"})
        return
    EVIDENCE["rubric_path"] = rubric_path
    EVIDENCE["rubric_digest"] = rubric_digest
    document["reviewed_rubric"] = text
    prompt = json.dumps(document).encode("utf-8")
    # superloop enter supplies HOME after selecting the registered private home and
    # changing UID. Never consult the host's or a worker's authentication path.
    home = os.environ["HOME"]
    auth = os.path.join(home, ".codex", "auth.json")
    EVIDENCE["sign_in_source"] = auth
    EVIDENCE["loop_uid"] = os.getuid()
    EVIDENCE["sign_in_absent"] = False
    try:
        auth_directory = os.lstat(os.path.join(home, ".codex"))
        if (not stat.S_ISDIR(auth_directory.st_mode)
                or auth_directory.st_uid != os.getuid()
                or auth_directory.st_mode & 0o022):
            raise ValueError("unsafe sign-in directory")
        auth_file = os.lstat(auth)
        own_sign_in = sign_in_usable(auth_file, auth_directory, os.geteuid())
    except FileNotFoundError:
        EVIDENCE["sign_in_absent"] = True
        own_sign_in = False
    except (OSError, ValueError):
        own_sign_in = False
    if not own_sign_in:
        emit({"service_status": "failure", "reason": "door-agent-projection-unavailable", "rubric_digest": rubric_digest})
        return
    try:
        admit_program(program, expected_uid)
    except RubricFailure as error:
        EVIDENCE["program_failure"] = error.evidence
        emit({"service_status": "failure", "reason": "door-agent-program-custody"})
        return
    root = os.path.join(os.environ["TMPDIR"], "door-agent")
    call = None
    auth_link = None
    process = None
    output = bytearray()
    stdout_eof = False
    stage = "setup"
    stderr_tail = StderrTail()
    signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM})
    try:
        os.makedirs(root, mode=0o700, exist_ok=True)
        metadata = os.lstat(root)
        if not stat.S_ISDIR(metadata.st_mode) or metadata.st_uid != os.getuid() or metadata.st_mode & 0o777 != 0o700:
            emit({"service_status": "failure", "reason": "door-agent-temporary-root"})
            return
        call = tempfile.mkdtemp(prefix="call-", dir=root)
        signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM})
        cwd = os.path.join(call, "cwd")
        config = os.path.join(call, "config")
        temporary = os.path.join(call, "tmp")
        os.mkdir(cwd, 0o700)
        os.mkdir(config, 0o700)
        os.mkdir(temporary, 0o700)
        EVIDENCE["working_directory_empty"] = os.listdir(cwd) == []
        EVIDENCE["working_directory_mode"] = os.stat(cwd).st_mode & 0o777
        # Authentication stays in loop custody. No credential byte is copied,
        # interpreted, emitted, or included in the request/response record.
        os.symlink(auth, os.path.join(config, "auth.json"))
        auth_link = os.lstat(os.path.join(config, "auth.json"))
        with open(os.path.join(config, "config.toml"), "x", encoding="utf-8") as file:
            file.write('approval_policy = "never"\nsandbox_mode = "read-only"\n'
                       'web_search = "disabled"\nmodel_provider = "vendor-proxy"\n'
                       'cli_auth_credentials_store = "file"\n'
                       '[model_providers.vendor-proxy]\nname = "vendor-proxy"\n'
                       'requires_openai_auth = true\nwire_api = "responses"\n'
                       'request_max_retries = 0\nstream_max_retries = 0\n')
        argv = [program, "exec", "--json", "--skip-git-repo-check", "-C", cwd,
                "-s", "read-only", "-m", model,
                "-c", "project_doc_max_bytes=0", "-c", "model_reasoning_effort=" + effort]
        for feature in ["shell_tool", "unified_exec", "code_mode_host", "multi_agent",
                        "apps", "plugins", "browser_use", "browser_use_external",
                        "computer_use", "image_generation", "view_image", "skill_search",
                        "skill_mcp_dependency_install", "tool_suggest"]:
            argv.extend(["--disable", feature])
        argv.extend(["-c", "mcp_servers={}", "-"])
        EVIDENCE["sandbox"] = "read-only"
        EVIDENCE["execution_tools"] = False
        EVIDENCE["agent_calls"] = 1
        EVIDENCE["available_wall_ms"] = int(remaining * 1000)
        EVIDENCE["cleanup_reserve_ms"] = 2000
        environment = {"HOME": call, "CODEX_HOME": config, "TMPDIR": temporary,
                       "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}
        # Adopt orphaned descendants so cleanup observes their termination.
        if ctypes.CDLL(None, use_errno=True).prctl(36, 1, 0, 0, 0) != 0:
            raise OSError("subreaper unavailable")
        stage = "spawn"
        # Cancellation during Popen cannot prove that no vendor was started.
        EVIDENCE["usage"] = usage_record(b"", None, True, True)
        process = subprocess.Popen(argv, cwd=cwd, env=environment,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, start_new_session=True)
        stage = "running"
        selector = selectors.DefaultSelector()
        os.set_blocking(process.stdin.fileno(), False)
        os.set_blocking(process.stdout.fileno(), False)
        os.set_blocking(process.stderr.fileno(), False)
        selector.register(process.stdin, selectors.EVENT_WRITE)
        selector.register(process.stdout, selectors.EVENT_READ)
        selector.register(process.stderr, selectors.EVENT_READ)
        output = bytearray()
        EVIDENCE["answer"] = {"parse_class": "not-parsed"}
        offset = 0
        status = None
        while selector.get_map():
            if time.monotonic() >= end:
                status = "timeout"
                break
            for key, _ in selector.select(min(0.02, max(0, end - time.monotonic()))):
                if key.fileobj is process.stdin:
                    try:
                        offset += os.write(key.fd, prompt[offset:])
                    except BrokenPipeError:
                        offset = len(prompt)
                    if offset == len(prompt):
                        selector.unregister(key.fileobj)
                        key.fileobj.close()
                else:
                    chunk = os.read(key.fd, 8192)
                    if key.fileobj is process.stderr:
                        stderr_tail.append(chunk)
                    else:
                        output.extend(chunk)
                        if not chunk:
                            stdout_eof = True
                    if not chunk:
                        selector.unregister(key.fileobj)
                    if len(output) > 65536:
                        status = "invalid-output"
                        break
            if status:
                break
        selector.close()
        EVIDENCE["answer"]["stdout_bytes"] = len(output)
        EVIDENCE["answer"]["stdout_class"] = stream_class(output, len(output) <= 65536)
        wait_remaining = max(0, end - time.monotonic())
        if status is None:
            try:
                if process.wait(timeout=wait_remaining) != 0:
                    status = "failure"
            except subprocess.TimeoutExpired:
                status = "timeout"
        if status:
            emit({"service_status": status, "reason": "door-agent-" + status, "rubric_digest": rubric_digest})
        else:
            text, observed_model = parse_answer(output, EVIDENCE["answer"])
            emit({"text": text, "model": observed_model, "rubric_digest": rubric_digest})
    except Cancelled:
        emit({"service_status": "timeout", "reason": "door-agent-cancelled", "rubric_digest": rubric_digest})
    except (ValueError, KeyError):
        emit({"service_status": "invalid-output", "reason": "door-agent-invalid-output", "rubric_digest": rubric_digest})
    except OSError as error:
        EVIDENCE["runner_stage"] = stage
        EVIDENCE["runner_errno"] = ("MISSING_ERRNO" if error.errno is None
                                    else errno.errorcode.get(error.errno, "UNRECOGNIZED_ERRNO"))
        emit({"service_status": "failure", "reason": "door-agent-runner-failure", "rubric_digest": rubric_digest})
        if process is None:
            EVIDENCE["usage"] = usage_record(b"", None, False)
            RESULT["agent_runner_stderr_tail"] = "runner " + stage + ": " + EVIDENCE["runner_errno"]
            RESULT["agent_runner_first_line"] = RESULT["agent_runner_stderr_tail"]
    finally:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        if process is not None:
            vendor_code = process.poll()
            EVIDENCE["usage"] = usage_record(
                output, vendor_code, True, not stdout_eof or vendor_code is None)
        signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM})
        if process is not None:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait()
            cleanup_end = started + remaining - 0.25
            while time.monotonic() < cleanup_end:
                try:
                    pid, _ = os.waitpid(-1, os.WNOHANG)
                    if pid == 0:
                        with open(f"/proc/self/task/{os.getpid()}/children", encoding="ascii") as children:
                            for word in children.read().split():
                                try:
                                    os.kill(int(word), signal.SIGKILL)
                                except ProcessLookupError:
                                    pass
                        time.sleep(0.005)
                except ChildProcessError:
                    EVIDENCE["children_reaped"] = True
                    break
            else:
                emit({"service_status": "failure", "reason": "door-agent-unreaped", "rubric_digest": rubric_digest})
        if call is not None:
            if auth_link is not None:
                try:
                    after = os.lstat(os.path.join(call, "config", "auth.json"))
                    intact = (stat.S_ISLNK(after.st_mode)
                              and (after.st_dev, after.st_ino) == (auth_link.st_dev, auth_link.st_ino)
                              and os.readlink(os.path.join(call, "config", "auth.json")) == auth)
                except OSError:
                    intact = False
                EVIDENCE["sign_in_link_preserved"] = intact
                if not intact:
                    emit({"service_status": "failure", "reason": "door-agent-sign-in-link-replaced", "rubric_digest": rubric_digest})
            shutil.rmtree(call)
            EVIDENCE["private_directory_removed"] = not os.path.exists(call)
        if process is not None:
            # Never wait for an escaped descendant retaining the pipe.
            stderr_eof, stderr_cleanup_cut = drain_stderr(
                process.stderr.fileno(), stderr_tail, cleanup_end)
            stderr_stream = bytes(stderr_tail.data)
            stderr_complete = stderr_tail.total == len(stderr_stream)
            if stderr_cleanup_cut:
                stderr_tail.append(b'\n[stderr end cut: cleanup deadline]\n')
            if "answer" in EVIDENCE:
                EVIDENCE["answer"]["stderr_bytes"] = stderr_tail.total
                EVIDENCE["answer"]["stderr_class"] = stream_class(
                    stderr_stream, stderr_complete)
            code = process.returncode
            RESULT["agent_runner_exit"] = (
                None if code is None else {"code": code} if code >= 0 else {"signal": -code})
            if RESULT.get("service_status") is not None:
                tail, first = refusal_stderr(
                    RESULT["service_status"], stderr_tail, stderr_eof, stderr_cleanup_cut)
                RESULT["agent_runner_stderr_tail"] = tail
                RESULT["agent_runner_first_line"] = first



if __name__ == "__main__":
    try:
        main()
    except Cancelled:
        emit({"service_status": "timeout", "reason": "door-agent-cancelled-before-start"})
    RESULT["runner_evidence"] = EVIDENCE
    RESULT.setdefault("agent_runner_exit", None)
    RESULT.setdefault("agent_runner_first_line", "")
    print(json.dumps(RESULT), flush=True)
