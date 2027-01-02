import { expect, it } from "vitest";
import { sendLatest } from "./latest";

const settle = () => new Promise((r) => setTimeout(r, 0));

it("sends one value at a time, and the latest one last", async () => {
  let value = "a";
  const sent: string[] = [];
  const ends: { ok: () => void; fail: (e: unknown) => void }[] = [];
  const share = sendLatest(
    () => value,
    (v) => (sent.push(v), new Promise<void>((ok, fail) => ends.push({ ok, fail }))),
  );
  share();
  for (value of ["b", "c", "d"]) share();
  await settle();
  // The first is still on its way: nothing may overtake it.
  expect(sent).toEqual(["a"]);
  ends[0].ok();
  await settle();
  expect(sent).toEqual(["a", "d"]);

  // A failure does not stop the later ones.
  value = "e";
  share();
  ends[1].fail("no");
  await settle();
  expect(sent).toEqual(["a", "d", "e"]);
  ends[2].fail("no");
  await settle();
  expect(sent).toHaveLength(3);
  value = "f";
  share();
  expect(sent).toEqual(["a", "d", "e", "f"]);
});
