# Releases

At the end of this guide you have published a release: the container images
that were built and tested on `main` for one commit, tagged with a version.
Nothing is rebuilt for a release.

## Images and tags

Leafshutter publishes two images to the GitHub Container Registry, for
`linux/amd64`:

| Image | Contains |
|---|---|
| `ghcr.io/feleuxens/leafshutter` | The `leafshutter` binary for `serve`, `worker` and `migrate`, with vips, ffmpeg and exiftool |
| `ghcr.io/feleuxens/leafshutter-web` | The web app |

Both images carry the same tags:

| Tag | Points to | Moves |
|---|---|---|
| `1.2.3` | Release 1.2.3 | Never |
| `1.2` | The highest 1.2.x release | With each newer 1.2.x release |
| `latest` | GitHub's latest release | With each stable release marked as latest |
| `1.3.0-rc.1` | A prerelease | Never; prereleases move no other tag |
| `edge` | The newest build of `main` | With each push to `main` |
| `sha-<commit>` | The build of one commit of `main` (full commit hash) | Only when that commit is built again |

For a server you update deliberately, use a version (`1.2.3`) or a line
(`1.2`). `edge` follows `main` and may break between releases.

## Publish a release

1. Set the new version in two places, without a leading `v`:
   - `version` under `[workspace.package]` in `Cargo.toml`;
   - `version` in `web/package.json`, then run `npm --prefix web install` so
     `web/package-lock.json` matches.

   Run `cargo check` so `Cargo.lock` picks up the version too.
2. Commit, push to `main`, and wait until the **CI** workflow for that commit
   has finished successfully. Its summary lists the two published images.
3. Check whether custom CSS may break. Run, with the tag of the previous
   release:

   ```sh
   python3 scripts/ci/theming_changes.py v1.2.2
   ```

   You should see `No variable or class name was removed since v1.2.2.` If
   it lists names instead, each one is a breaking change for custom CSS:
   list them under a heading **Breaking changes** in the release notes in
   step 5, with the name that replaces each one, if any.
4. On GitHub, open **Releases → Draft a new release**. Create the tag `v` plus
   the version, for example `v1.2.3`, on that commit.
5. Give the release a title and write the release notes. If it fixes a
   security issue, put the word `Security` in the title, for example `v1.2.3 Security fix`. Instances
   that check for updates then show their admins a red notice instead of the
   usual one, also when they skip this release for a later one.
6. For a version like `1.3.0-rc.1`, tick **Set as a pre-release**. Otherwise
   leave **Set as the latest release** ticked if `latest` should move to it.
7. Choose **Publish release**.

The release starts the **CI** workflow again, but only its **Promote release
images** job runs. When it finished successfully, its summary lists every tag
it set and the digest each one points to.

## What the release checks

Before setting any tag, the release job checks that:

- the tag (`v1.2.3`) matches the version in `Cargo.toml` and
  `web/package.json`;
- a version with a prerelease part (`-rc.1`) was published as a prerelease,
  and the release isn't a draft;
- both images of the release commit exist, come from this repository, and
  were built by one successful run of the CI workflow on `main`, which also
  ran all the checks;
- a version tag that already exists points to the same image. A published
  version is never replaced, even by a rebuild of the same commit.

The images are then copied by digest, and each copy is checked against the
source digest. `1.2` moves only when no higher 1.2.x release exists, so a late
fix for an older patch release doesn't move it back. `latest` moves only when
GitHub marks this release as the latest.

## When something fails

| Message in the release job | What to do |
|---|---|
| The release tag doesn't match the version | Delete the release and its tag, set the version (step 1), and release again |
| Can't read …:sha-… | The commit has no images yet. Wait for the CI run on `main` to finish, then rerun the job |
| … isn't a successful main build of the release commit | The CI run for that commit failed or was cancelled. Fix `main`, release a new commit |
| … already names another image | That version was published before with other images. Use a new version |

Tags are set one after another. If the job stops partway, rerun it: tags it
already set point to the same images and are accepted again.

If you mark a release as latest after its job finished, rerun the job so
`latest` moves.

## How main builds work

Every push to `main` runs the checks, then builds both images and pushes them
as `sha-<commit>`. Each image records the commit, the repository and the CI
run that built it; the release job relies on that record.

`edge` moves only after both images are pushed, and only if this run is still
the newest build of `main`. A slow or retried older run can't move `edge` back.

Pull requests run the checks and build both images without pushing them.

The publishing jobs use the workflow's own `GITHUB_TOKEN`; no personal token is
needed. The scripts behind the image tags live in `scripts/ci/` and are tested
with `just test-scripts`.

## Pull the images

The images are public when the package is public. Package visibility on GitHub
is separate from the repository's: after the first push to `main`, check
**Packages → leafshutter → Package settings → Change visibility**. If a package
is private, sign in before pulling:

```sh
docker login ghcr.io -u YOUR_GITHUB_USERNAME
```

Enter a personal access token with the `read:packages` scope as the password.
