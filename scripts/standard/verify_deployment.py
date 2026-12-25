"""Validate local evidence from the owner's installed runner after a runtime deployment."""
import datetime as dt
import json
import os
import sys


def read_record(variable):
    with open(os.environ[variable], encoding="utf-8") as stream:
        return json.load(stream)


def timestamp(value):
    return dt.datetime.fromisoformat(value.replace("Z", "+00:00"))


def verified():
    env = os.environ
    report = read_record("RESULTS")
    host, name = env["RUNNER_HOST"], env["CHECK"]
    if not host.strip() or not name.strip() or report["host"] != host:
        return False

    # A partial run may have a fresh summary and an old record for another check.
    check, = (row for row in report["checks"] if row["name"] == name)
    deployed = timestamp(env["DEPLOYED_AT"])
    started = timestamp(check["started"])
    now = dt.datetime.now(dt.timezone.utc)
    if check.get("carried") or check.get("problems") or not deployed < started <= now:
        return False
    if type(check["exit"]) is not int or check["exit"] != 0 or check["verdict"] != "HEALTHY":
        return False

    if env["CHECK_CHANGED"] == "no":
        return True
    if env["CHECK_CHANGED"] != "yes":
        return False
    proof = read_record("ALERT_RESULT")
    return (proof["check"] == name and proof["host"] == host and proof["isolated"] is True
            and deployed < timestamp(proof["tested_at"]) <= now
            and isinstance(proof["failure"], str) and proof["failure"].strip()
            and proof["alert"] == proof["failure"])


if __name__ == "__main__":
    try:
        sys.exit(0 if verified() else 1)
    except (OSError, KeyError, TypeError, ValueError, AttributeError, OverflowError):
        sys.exit(2)
