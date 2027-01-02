import { describe, expect, it } from "vitest";
import {
  ELLIPSIS,
  describeLink,
  fileTarget,
  hasLongLine,
  hostMismatch,
  isTypedInput,
  linkKind,
  middleTruncate,
  splitLineSuffix,
  stripLine,
  textHost,
  tildePath,
  truncatePath,
  truncateUrl,
} from "./links";

describe("splitLineSuffix", () => {
  it("reads #L<n>, ranges and columns", () => {
    expect(splitLineSuffix("/a/b.ts#L12")).toEqual({ path: "/a/b.ts", line: 12 });
    expect(splitLineSuffix("/a/b.ts#L12-L20")).toEqual({ path: "/a/b.ts", line: 12 });
    expect(splitLineSuffix("/a/b.ts#L3C4")).toEqual({ path: "/a/b.ts", line: 3 });
  });
  it("reads :<n> and :<n>:<col>", () => {
    expect(splitLineSuffix("/a/b.ts:7")).toEqual({ path: "/a/b.ts", line: 7 });
    expect(splitLineSuffix("/a/b.ts:7:2")).toEqual({ path: "/a/b.ts", line: 7 });
  });
  it("leaves paths without a suffix alone", () => {
    expect(splitLineSuffix("/a/b.ts")).toEqual({ path: "/a/b.ts", line: null });
    expect(splitLineSuffix("/a/v1:x/b.ts")).toEqual({ path: "/a/v1:x/b.ts", line: null });
  });
  it("drops line 0 but still strips the suffix", () => {
    expect(splitLineSuffix("/a/b.ts:0")).toEqual({ path: "/a/b.ts", line: null });
  });
});

describe("fileTarget", () => {
  it("decodes the path and takes the line from the fragment or the path", () => {
    expect(fileTarget("file:///home/me/My%20Notes.md")).toEqual({ path: "/home/me/My Notes.md", line: null });
    expect(fileTarget("file:///home/me/a.ts#L40")).toEqual({ path: "/home/me/a.ts", line: 40 });
    expect(fileTarget("file:///home/me/a.ts:9")).toEqual({ path: "/home/me/a.ts", line: 9 });
    expect(fileTarget("file://localhost/etc/hosts")).toEqual({ path: "/etc/hosts", line: null });
  });
  it("ignores other fragments and the query", () => {
    expect(fileTarget("file:///home/me/a.md#intro")).toEqual({ path: "/home/me/a.md", line: null });
    expect(fileTarget("file:///home/me/a.md?x=1")).toEqual({ path: "/home/me/a.md", line: null });
  });
  it("is null for other schemes and junk", () => {
    expect(fileTarget("https://example.com/a")).toBeNull();
    expect(fileTarget("not a uri")).toBeNull();
  });
});

describe("tildePath", () => {
  it("replaces the home prefix only at a path boundary", () => {
    expect(tildePath("/home/me/.claude/CLAUDE.md", "/home/me")).toBe("~/.claude/CLAUDE.md");
    expect(tildePath("/home/me", "/home/me/")).toBe("~");
    expect(tildePath("/home/meadow/x", "/home/me")).toBe("/home/meadow/x");
    expect(tildePath("/etc/hosts", undefined)).toBe("/etc/hosts");
  });
});

describe("truncation", () => {
  it("leaves short text alone", () => {
    expect(middleTruncate("short", 10)).toBe("short");
    expect(truncateUrl("https://a.dev/x", 40)).toBe("https://a.dev/x");
  });
  it("cuts the middle and respects the limit", () => {
    const s = "abcdefghijklmnopqrstuvwxyz";
    const out = middleTruncate(s, 12);
    expect(out.length).toBe(12);
    expect(out.startsWith("abcde")).toBe(true);
    expect(out.endsWith("vwxyz")).toBe(true);
    expect(out).toContain(ELLIPSIS);
  });
  it("keeps the scheme and host whole", () => {
    const url = `https://docs.example.com/${"a".repeat(80)}/end.html`;
    const out = truncateUrl(url, 50);
    expect(out.startsWith("https://docs.example.com/")).toBe(true);
    expect(out.endsWith("end.html")).toBe(true);
    expect(out.length).toBe(50);
  });
  it("keeps the host even when the host alone is over the limit", () => {
    const url = `https://${"sub.".repeat(20)}example.com/path/to/page`;
    const out = truncateUrl(url, 20);
    expect(out.startsWith(`https://${"sub.".repeat(20)}example.com`)).toBe(true);
    expect(out).toContain(ELLIPSIS);
  });
  it("gives a path's end the larger share", () => {
    const out = truncatePath("~/Develop/products/some/deep/folder/structure/file-name.ts", 30);
    expect(out.length).toBe(30);
    expect(out.endsWith("file-name.ts")).toBe(true);
  });
});

describe("textHost and hostMismatch", () => {
  it("recognises URL-like text", () => {
    expect(textHost("https://GitHub.com/x")).toBe("github.com");
    expect(textHost("www.github.com")).toBe("github.com");
    expect(textHost("github.com/anthropics")).toBe("github.com");
    expect(textHost("(https://a.dev/x).")).toBe("a.dev");
  });
  it("does not treat file names and words as URLs", () => {
    expect(textHost("README.md")).toBeNull();
    expect(textHost("src/app/links.ts")).toBeNull();
    expect(textHost("click here")).toBeNull();
    expect(textHost("docs")).toBeNull();
  });
  it("warns only when URL-like text names another host", () => {
    expect(hostMismatch("https://github.com/x", "https://evil.example/x")).toBe(true);
    expect(hostMismatch("github.com/x", "https://github.com/y")).toBe(false);
    expect(hostMismatch("www.github.com", "https://github.com")).toBe(false);
    expect(hostMismatch("https://GITHUB.com", "https://github.com/")).toBe(false);
    expect(hostMismatch("the docs", "https://evil.example")).toBe(false);
    expect(hostMismatch(null, "https://evil.example")).toBe(false);
    expect(hostMismatch("https://github.com/x", "file:///etc/passwd")).toBe(true);
  });
});

describe("linkKind", () => {
  it("matches openLink's scheme rules", () => {
    expect(linkKind("https://a.dev")).toBe("web");
    expect(linkKind("http://a.dev")).toBe("web");
    expect(linkKind("mailto:x@a.dev")).toBe("mail");
    expect(linkKind("file:///etc/hosts")).toBe("file");
    expect(linkKind("javascript:alert(1)")).toBe("refused");
    expect(linkKind("vscode://file/x")).toBe("refused");
    expect(linkKind("nonsense")).toBe("refused");
  });
});

describe("describeLink", () => {
  const home = "/home/me";
  it("shows a web link as is, with no note", () => {
    const d = describeLink("https://a.dev/x", { home, max: 80 });
    expect(d).toEqual({ target: "https://a.dev/x", note: null, mismatch: false });
    expect(stripLine(d)).toBe("https://a.dev/x");
  });
  it("shows a file link as a tilde path with its line and action", () => {
    const d = describeLink("file:///home/me/.claude/CLAUDE.md#L3", { home, max: 80, action: "editor" });
    expect(d.target).toBe("~/.claude/CLAUDE.md:3");
    expect(stripLine(d)).toBe("~/.claude/CLAUDE.md:3 - opens in editor, Ctrl+click shows in file manager");
    expect(describeLink("file:///etc/hosts", { home, max: 80, action: "manager" }).note).toBe("shows in file manager");
    expect(describeLink("file:///p/a.ts", { home, max: 80, action: "viewer" }).note).toBe("opens read-only, Ctrl+click shows in file manager");
    expect(describeLink("file:///etc/hosts", { home, max: 80 }).note).toBe("checking");
  });
  it("marks characters that would disguise a path", () => {
    const d = describeLink("file:///p/a%E2%80%AEgnp.sh%0Ab%1b", { home, max: 80, action: "viewer" });
    expect(d.target).toBe("/p/a\ufffdgnp.sh\ufffdb\ufffd");
    expect(fileTarget("file:///p/a%E2%80%AEgnp.sh")!.path).toBe("/p/a\u202egnp.sh");
    expect(describeLink("https://a.dev/\u202ex", { max: 80 }).target).toBe("https://a.dev/\ufffdx");
    expect(describeLink("file:///p/r%C3%A9sum%C3%A9%20%E6%97%A5.md", { home, max: 80 }).target).toBe("/p/r\u00e9sum\u00e9 \u65e5.md");
  });
  it("notes refused schemes and the text mismatch", () => {
    expect(describeLink("javascript:alert(1)", { max: 80 }).note).toBe("cannot be opened");
    const d = describeLink("https://evil.example/login", { max: 80, visible: "https://github.com/login" });
    expect(d.mismatch).toBe(true);
    expect(stripLine(d)).toBe("https://evil.example/login - different from the text");
  });
});

describe("hasLongLine", () => {
  it("looks at each line, whatever ends it", () => {
    const line = "a".repeat(10_000);
    for (const end of ["", "\n", "\r\n", "\r"]) expect(hasLongLine(line + end + line.slice(end ? 0 : 10_000))).toBe(false);
    expect(hasLongLine(`${line}a`)).toBe(true);
    expect(hasLongLine(`x\n${line}a\ny`)).toBe(true);
    expect(hasLongLine("")).toBe(false);
  });
});

describe("isTypedInput", () => {
  it("counts keys and pastes, not mouse or focus reports", () => {
    expect(isTypedInput("a")).toBe(true);
    expect(isTypedInput("\r")).toBe(true);
    expect(isTypedInput("\x1b[A")).toBe(true);
    expect(isTypedInput("\x1b[<0;10;5M")).toBe(false);
    expect(isTypedInput("\x1b[M !!")).toBe(false);
    expect(isTypedInput("\x1b[I")).toBe(false);
    expect(isTypedInput("\x1b[O")).toBe(false);
  });
});
