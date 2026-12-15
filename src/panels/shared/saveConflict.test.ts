import { describe, expect, it } from "vitest";
import { checkSave, conflictText } from "./saveConflict";

describe("checkSave", () => {
  it("writes when the disk still matches the baseline", () => {
    expect(checkSave("old", "old", "mine")).toBe("write");
  });

  it("writes a new file that is still absent", () => {
    expect(checkSave(null, null, "mine")).toBe("write");
    expect(checkSave(null, null, "")).toBe("write");
  });

  it("reports a file changed on disk", () => {
    expect(checkSave("old", "theirs", "mine")).toBe("changed");
  });

  it("reports a new file that appeared on disk meanwhile as changed", () => {
    expect(checkSave(null, "theirs", "mine")).toBe("changed");
    expect(checkSave(null, "", "mine")).toBe("changed");
  });

  it("reports a file deleted on disk as gone", () => {
    expect(checkSave("old", null, "mine")).toBe("gone");
    expect(checkSave("", null, "mine")).toBe("gone");
  });

  it("treats the disk already holding my text as saved", () => {
    expect(checkSave("old", "mine", "mine")).toBe("saved");
    expect(checkSave(null, "mine", "mine")).toBe("saved");
    expect(checkSave("mine", "mine", "mine")).toBe("saved");
  });
});

describe("conflictText", () => {
  it("words the changed and gone cases", () => {
    expect(conflictText("changed")).toBe("This file changed on disk since you opened it.");
    expect(conflictText("gone")).toBe("This file was deleted on disk since you opened it.");
  });
});
