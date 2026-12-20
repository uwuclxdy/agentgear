# per-harness docker legs

each `<harness>/Dockerfile` runs the fixture plugin's install against the **real**
harness CLI in a throwaway container, proving our written config is one the tool
actually ingests. the hermetic rust tests (`crates/host-fixture/tests/<harness>.rs`)
own correctness; this leg owns "the real CLI accepts it".

## run

```sh
crates/host-fixture/tests/docker/run.sh <harness>
```

`<harness>` is any dir here holding a `Dockerfile` (19 today).

`run.sh` builds `<harness>/Dockerfile` (context = repo root) and runs it; a nonzero
container exit fails the leg. It needs Docker with the buildx plugin (the Dockerfiles
use `RUN` heredocs, a BuildKit feature) and errors early if buildx is missing.

## what each Dockerfile must do (the contract)

owned by that harness's workflow, disjoint from every other file:

1. **stage 1 (`rust`)**: build `host_fixture` (the fixture host binary).
2. **stage 2**: base image with the real `<harness>` CLI installed (pin a version; a URL-pinned artifact pins its url and sha512 beside it),
   copy `host_fixture` in, put it on `PATH`.
3. run `host_fixture setup --agent <harness>` — installs only that backend, so no
   `claude` is needed in the image.
4. **assert present**: native `mcp list` where the CLI is auth-free, else parse the
   written config file. the `ez-fixture` server must be listed.
5. run `host_fixture uninstall`, then **assert gone**: the server is removed and any
   pre-seeded unrelated user entry survived. seed that entry before `setup`: removal
   prunes a container our own keys emptied and deletes a config file left holding
   nothing, so an unseeded leg has no file left to parse.
6. exit nonzero on any failed assertion.
7. **npm legs**: `COPY` `installed-vs-pin.sh` and the leg's own Dockerfile into the image, and the entrypoint runs the helper as its last assert, so nothing can install after the compare; the package reaches the helper as two args split at the scope slash, which protects the bump planner's package-word scan (the check's one-needle-match invariant holds because the call line itself carries no `npm install -g <pkg>@`); an unscoped package (none today) would pass the whole name as the first part and an empty second part.

## notes

- keep the assertion inside the container so the leg is hermetic (no host state).
- every leg dir must be classified exactly once in `pin-staleness.sh`: `LEGS` (pinned, checked) or `UNPINNED` (never parsed); a leg in neither list, in both, or listed without its Dockerfile fails that run. the scheduled `.github/workflows/pin-staleness.yml` compares every `LEGS` pin with its vendor daily and fails naming every stale pin.
- the scheduled `.github/workflows/pin-bump.yml` turns that alarm into a PR: `bump-stale-pins.sh` plans off the saved check log's `STALE:` summary line and, for a multi-field pin, its `BUMP:` payload (the check stays the single version source; allowance and failure rows stay a human's work) and bumps exactly those pins; the workflow then verifies the legs on the pushed branch and opens the PR only when every leg is green — a `GITHUB_TOKEN` PR's `pull_request` run is created but gated at `action_required` with no job executed, so the legs run in the bump workflow's own matrix; after the planned legs pass the PR job confirms today's open bump PR as the replacement, then comments `Superseded by #<n>.` (n being today's PR number) on every older open bump PR the workflow itself opened and closes them without deleting their branches.
- the PR job needs the repo's "Allow GitHub Actions to create and approve pull requests" setting on.
- a pinned leg names its version only on the lines that pin it, and a drift assert reads it back rather than repeating it (copilot-cli from npm's installed `package.json`, antigravity-cli and droid from `$version`): `bump-stale-pins.sh` refuses a bump that would leave the old pin, or the package as a word (`<pkg>` or `<pkg>@...`), on a live line the plan does not move, and `pin_bump_planner.rs` holds every real leg to that.
- the qwen-code and antigravity-cli legs run the harness's own writer between `setup` and `uninstall` (`qwen mcp add -s user`, `agy mcp add`), asserting our entries, the user's seeded keys and the native entry all survive it — the two-independent-writers proof no hermetic test can reach.
- the augment, gemini and kimi legs fail on a nonzero exit from their native check and assert the mcp and hook bodies by parsed content (exact keys, `command`+`args`) instead of a `grep -q 'ez-fixture'` presence substring; absence after uninstall and the skill/command files are still checked by substring or file existence.
- point the harness at a throwaway `$HOME` / config dir inside the image; never the
  builder's real config.
- CI wires one matrix leg per harness calling `run.sh <harness>`; each Dockerfile lands with its backend.
- a real tool-call round-trip is out of reach today: every backed CLI routes MCP tool
  invocation through the model in an agent session (auth-gated + non-deterministic),
  and none ships a `mcp call` verb. The native `mcp list` above is the deepest
  auth-free proof of ingestion. The `ez-fixture` server advertises a `ping` tool
  (`host_fixture mcp`) for the day a CLI ships `mcp call`.
- sweeping every leg locally: loop `run.sh` over the dirs holding a `Dockerfile`,
  sequentially. **never build two legs concurrently.** They contend on the shared
  buildkit cache, and the per-leg image tags (`agentgear-harness-<id>`) do not isolate
  the layer store.
- a leg that dies deterministically in `exporting layers` with `failed to open writer:
  ref moby/... locked: unavailable` hit moby's containerd-store duplicate-layer export
  bug on the host, not a defect in the leg. `docker builder prune -af` clears it. Seen
  on openclaw across two consecutive runs (2026-07-16); the CLI installed clean every
  time once pruned.
