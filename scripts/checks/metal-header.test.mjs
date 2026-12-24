import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
const read = name => readFile(new URL(`../../crates/vorkui/${name}`, import.meta.url), "utf8");

// A mismatched field can change every instance in the same draw call without
// changing the size of the buffer or triggering a compiler diagnostic.
test("Metal instances and draw batches agree on field types and order", async () => {
  const rust = await read("src/render.rs");
  for (const [name, file] of [["VKItem", "native/Paint.h"], ["VKBatch", "native/Renderer.m"]]) {
    const native = await read(file);
    const body = new RegExp(`struct ${name}\\s*\\{([^}]*)\\}`);
    const members = native.match(body)[1].trim().split(";").filter(Boolean);
    const types = { float4: "[f32;4]", uint4: "[u32;4]", uint32_t: "u32", "void*": "*mutc_void" };
    const layout = members.map(field => {
      const [, type, key] = field.trim().match(/^(.+?)(\w+)$/);
      const expected = types[type.replace(/\s/g, "")];
      assert.ok(expected, field);
      return `${key}:${expected}`;
    });
    assert.deepEqual(rust.match(body)[1].replace(/\s/g, "").split(",").filter(Boolean), layout, name);
  }
});
