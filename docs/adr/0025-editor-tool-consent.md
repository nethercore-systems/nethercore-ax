# ADR 0025: Enable an exact project tool with explicit grants

[Proposal](https://github.com/nethercore-systems/nethercore-ax/issues/103#issuecomment-7396947752) · [Owner approval](https://github.com/nethercore-systems/nethercore-ax/issues/103#issuecomment-7401305103)

Discover tools by reading bounded, validated manifest metadata, without running code or registering commands. Show the tool, version and requested operations before consent. Store approval outside the project and bind it to this project, the tool contents (including imports), and exact grants. A changed, denied or incompatible tool stays inactive. Blanket project trust would allow a newly added tool to inherit earlier consent.

Start each explicitly trusted tool in its own metered Luau VM. Host-issued handles grant only named project operations, never OS paths or ambient Editor/System powers. The host owns command registrations by instance. Apply document edits via ADR 0011: invalid or unauthorized edits change neither the document nor undo history.

On revocation, unload or quota exhaustion stop dispatch, invalidate grants and registrations, refuse stale edits and job publications, cancel owned jobs, then release resources once native work is quiescent. Already committed valid edits stand; re-enabling creates a fresh identity. A separate VM is simpler than a brokered process but cannot isolate a native crash or interrupt a blocked native call. Defer untrusted third-party execution and unbounded native work; reconsider process isolation before supporting either.

The Windows host fixture exercised grant denial, handle expiration across restart and budget exhaustion, not a production loader or revocation of native work in flight. #113 owns real registration/unload coverage and still depends on #47.
