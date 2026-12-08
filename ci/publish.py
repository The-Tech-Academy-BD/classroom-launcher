"""Release input verification and GitHub draft promotion."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib
import urllib.parse
import urllib.request
import zipfile


VARIANTS = ("windows-x64", "windows-arm64", "macos-universal", "source")


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def version():
    manifest = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))["package"]
    lock = tomllib.loads(Path("Cargo.lock").read_text(encoding="utf-8"))["package"]
    matches = [package["version"] for package in lock if package["name"] == manifest["name"]]
    value = manifest["version"]
    if matches != [value] or not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", value):
        raise ValueError("Cargo.toml and Cargo.lock must contain the same release version")
    return value


def validate_source():
    tag = f"v{version()}"
    head = command("git", "rev-parse", "HEAD")
    event = os.environ["GITHUB_EVENT_NAME"]
    ref = os.environ["GITHUB_REF"]
    if head != os.environ["GITHUB_SHA"]:
        raise ValueError("Checked out commit differs from workflow commit")
    if not ((event == "push" and ref == f"refs/tags/{tag}")
            or (event == "workflow_dispatch" and ref == "refs/heads/main")):
        raise ValueError("Run from main or push the tag matching Cargo's version")
    notes = Path(".github/release-notes") / f"{tag}.md"
    if not notes.read_text(encoding="utf-8").strip():
        raise ValueError("A human-authored versioned release note is required")
    return tag, head, notes


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_archives(dist, tag):
    names = {f"TTA-Classroom-{tag.removeprefix('v')}-{variant}.zip" for variant in VARIANTS}
    paths = {path.name: path for path in dist.iterdir()}
    if paths.keys() != names:
        raise ValueError(f"Unexpected downloads: {sorted(paths.keys() ^ names)}")
    for archive in paths.values():
        if not archive.is_file() or archive.is_symlink():
            raise ValueError(f"Expected a regular archive: {archive.name}")
        with zipfile.ZipFile(archive) as contents:
            if not contents.namelist() or contents.testzip() is not None:
                raise ValueError(f"Invalid ZIP: {archive.name}")
    checksums = {name: digest(path) for name, path in sorted(paths.items())}
    sums = dist / "SHA256SUMS.txt"
    sums.write_bytes("".join(f"{sha}  {name}\n" for name, sha in checksums.items()).encode("ascii"))
    return {**checksums, sums.name: digest(sums)}


def api(endpoint, *, method="GET", payload=None, paginate=False):
    args = ["gh", "api", "--method", method]
    if paginate:
        args += ["--paginate", "--slurp"]
    if payload is None:
        return json.loads(command(*args, endpoint))
    result = subprocess.run(
        [*args, endpoint, "--input", "-"], input=json.dumps(payload),
        text=True, check=True, stdout=subprocess.PIPE,
    )
    return json.loads(result.stdout)


def verify_release_slot(repo, tag, *, draft_id=None):
    pages = api(f"repos/{repo}/releases?per_page=100", paginate=True)
    if any(release["tag_name"] == tag and (draft_id is None or release["id"] != draft_id)
           for page in pages for release in page):
        raise ValueError(f"{tag} already has a release or draft. Review it before retrying.")


def verify_tag(repo, tag, expected_commit, *, create=False):
    tag_ref = f"refs/tags/{tag}"
    result = command("git", "ls-remote", "origin", tag_ref, f"{tag_ref}^{{}}")
    refs = {ref: sha for sha, ref in (line.split() for line in result.splitlines())}
    if not refs and create:
        try:
            api(f"repos/{repo}/git/refs", method="POST",
                payload={"ref": tag_ref, "sha": expected_commit})
        except subprocess.CalledProcessError:
            # A concurrent creator can be accepted only if its exact commit matches.
            verify_tag(repo, tag, expected_commit)
            return
        verify_tag(repo, tag, expected_commit)
        return
    commit = refs.get(f"{tag_ref}^{{}}", refs.get(tag_ref))
    if commit != expected_commit:
        raise ValueError(f"{tag_ref} is missing or differs from the built commit")


def upload(repo, release_id, path):
    query = urllib.parse.urlencode({"name": path.name})
    url = f"https://uploads.github.com/repos/{repo}/releases/{release_id}/assets?{query}"
    with path.open("rb") as stream:
        request = urllib.request.Request(url, data=stream, method="POST", headers={
            "Authorization": f"Bearer {os.environ['GH_TOKEN']}",
            "Content-Type": "application/octet-stream",
            "Content-Length": str(path.stat().st_size),
            "Accept": "application/vnd.github+json",
        })
        # API endpoints are fixed; do not follow redirects with credentials.
        class RejectRedirects(urllib.request.HTTPRedirectHandler):
            def redirect_request(self, req, fp, code, msg, headers, newurl):
                raise ValueError(f"Unexpected asset upload redirect: HTTP {code}")

        with urllib.request.build_opener(RejectRedirects()).open(request, timeout=300) as response:
            if response.status != 201:
                raise ValueError(f"Unexpected upload response for {path.name}: {response.status}")


def verify_uploaded_assets(repo, release_id, expected):
    assets = api(f"repos/{repo}/releases/{release_id}/assets?per_page=100")
    actual = {asset["name"]: asset.get("digest") for asset in assets if asset["state"] == "uploaded"}
    if len(assets) != len(expected) or actual != {key: f"sha256:{value}" for key, value in expected.items()}:
        raise ValueError("GitHub's draft asset names or digests differ from the verified downloads")


def publish(dist):
    tag, commit, notes = validate_source()
    checksums = verify_archives(dist, tag)
    repo = os.environ["GITHUB_REPOSITORY"]
    verify_release_slot(repo, tag)
    verify_tag(repo, tag, commit, create=os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch")
    verify_release_slot(repo, tag)
    draft = api(f"repos/{repo}/releases", method="POST", payload={
        "tag_name": tag, "target_commitish": commit, "name": f"TTA Classroom {tag}",
        "body": notes.read_text(encoding="utf-8"), "draft": True, "prerelease": True,
        "make_latest": "false",
    })
    release_id = draft["id"]
    if not draft["draft"] or draft["tag_name"] != tag:
        raise ValueError("Release creation did not return the expected draft")
    print(f"Created draft {release_id} for {tag}. A failed upload leaves it private for review.", flush=True)
    for name in checksums:
        upload(repo, release_id, dist / name)
    verify_uploaded_assets(repo, release_id, checksums)
    verify_release_slot(repo, tag, draft_id=release_id)
    verify_tag(repo, tag, commit)
    current = api(f"repos/{repo}/releases/{release_id}")
    if not current["draft"] or current["tag_name"] != tag or not current["prerelease"]:
        raise ValueError("Draft state changed before publication")
    release = api(f"repos/{repo}/releases/{release_id}", method="PATCH",
                  payload={"draft": False, "prerelease": True, "make_latest": "false"})
    if release["draft"] or not release["prerelease"] or release["tag_name"] != tag:
        raise ValueError("GitHub did not return the expected published prerelease")
    print(release["html_url"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--publish", type=Path, metavar="DIST")
    args = parser.parse_args()
    if args.publish is None:
        print(validate_source()[0])
    else:
        publish(args.publish)


if __name__ == "__main__":
    main()
