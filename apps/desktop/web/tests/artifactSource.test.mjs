import { test } from "node:test";
import assert from "node:assert/strict";
import { isArtifactDeleted, previewKind, recordFailure, resolveSource } from "../src/lib/artifactSource.ts";

const none = () => ({ thumbs: new Set(), files: new Set() });

test("a failed thumbnail falls back to the file, then to missing", () => {
  const failures = none();
  const at = () => resolveSource("thumb", "file", failures);
  assert.deepEqual(at(), { src: "thumb", thumb: true, failed: false });
  assert.equal(previewKind("image", at()), "image");
  assert.ok(recordFailure(at(), failures));
  assert.deepEqual(at(), { src: "file", thumb: false, failed: false });
  assert.equal(previewKind("image", at()), "image");
  assert.ok(recordFailure(at(), failures));
  assert.deepEqual(at(), { src: "file", thumb: false, failed: true });
  assert.equal(previewKind("image", at()), "missing");
  assert.equal(previewKind("mask", at()), "missing");
  assert.ok(!recordFailure(at(), failures), "a repeated error changes nothing");
});
test("a repaired thumbnail is used even after the file failed", () => {
  const failures = { thumbs: new Set(["thumb"]), files: new Set(["file"]) };
  assert.equal(previewKind("image", resolveSource("thumb?v=1", "file", failures)), "image");
});
test("an item without a thumbnail goes from its file to missing", () => {
  const failures = none();
  recordFailure(resolveSource(undefined, "file", failures), failures);
  assert.ok(resolveSource(undefined, "file", failures).failed);
  assert.ok(!resolveSource(undefined, "other", failures).failed);
});
test("a video goes from poster to its own frame to missing", () => {
  const failures = none();
  const kinds = [];
  for (let i = 0; i < 3; i++) {
    const source = resolveSource("poster", "clip", failures);
    kinds.push(previewKind("video", source));
    recordFailure(source, failures);
  }
  assert.deepEqual(kinds, ["image", "video", "missing"]);
});
test("audio keeps its icon", () => {
  assert.equal(previewKind("audio", { src: "song", thumb: false, failed: true }), "audio");
});
test("deletion is only known once the board has loaded", () => {
  assert.ok(!isArtifactDeleted("a", null));
  assert.ok(!isArtifactDeleted("a", undefined));
  assert.ok(!isArtifactDeleted("a", { artifacts: [{ id: "a" }] }));
  assert.ok(isArtifactDeleted("a", { artifacts: [{ id: "b" }] }));
  assert.ok(isArtifactDeleted("a", { artifacts: [] }));
});
