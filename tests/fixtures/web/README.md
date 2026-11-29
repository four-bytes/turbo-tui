# Dual UI protocol fixtures

`demo-display-list.json` is the golden serialization of `RecordingCanvas` output
for the test app in `tests/web_protocol.rs` (`.id` values are normalised to
first-seen ordinals because `ViewId` comes from a process-global counter).

Regenerate after an intentional protocol/display-list change:

```text
UPDATE_WEB_SNAPSHOT=1 cargo test --all-features --test web_protocol
```

Then review the diff before committing: any change to op shapes is a protocol
change and belongs in the ADR.
