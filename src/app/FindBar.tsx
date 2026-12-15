// The find bar (CONTRACT.md "Find in terminal"): top right of a terminal pane,
// shown while its tab's find state is open. Typing searches as you type, Enter
// and Shift+Enter step, Esc closes and returns to the terminal.
import { useEffect, useRef } from "react";
import { useAtomValue } from "jotai";
import { CaseSensitive, ChevronDown, ChevronUp, Regex, X } from "lucide-react";
import { counterText, EMPTY_FIND, queryError } from "./find";
import { closeFind, findAtom, findFocusAtom, findStep, setFindFlag, setFindQuery } from "./findState";
import { IconButton } from "./ui";

export function FindBar({ tabKey }: { tabKey: string }) {
  const s = useAtomValue(findAtom)[tabKey] ?? EMPTY_FIND;
  return s.open ? <Bar tabKey={tabKey} /> : null;
}

const toggle =
  "inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-ui transition-colors " +
  "focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent";

function Bar({ tabKey }: { tabKey: string }) {
  const s = useAtomValue(findAtom)[tabKey] ?? EMPTY_FIND;
  const focus = useAtomValue(findFocusAtom);
  const input = useRef<HTMLInputElement>(null);
  const counter = counterText(s);
  const id = `find-${tabKey}`;
  const n = focus?.key === tabKey ? focus.n : 0;

  // Opening (and Ctrl+Shift+F again) focuses the input with the last query selected.
  useEffect(() => {
    if (!n) return;
    input.current?.focus();
    input.current?.select();
  }, [n]);

  const flag = (name: "caseSensitive" | "regex", label: string, Icon: typeof Regex) => (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={s[name]}
      className={`${toggle} ${s[name] ? "bg-accent/20 text-fg" : "text-fg-muted hover:bg-bg-hover hover:text-fg"}`}
      onClick={() => {
        setFindFlag(tabKey, name, !s[name]);
        input.current?.focus();
      }}
    >
      <Icon size={14} strokeWidth={1.75} />
    </button>
  );

  return (
    <div
      role="search"
      data-find-bar={tabKey}
      className="absolute right-4 top-1.5 z-20 flex items-center gap-0.5 rounded-ui border border-border bg-bg-raised py-0.5 pl-2 pr-0.5 text-xs shadow-lg"
    >
      <label htmlFor={id} className="sr-only">
        Find in terminal
      </label>
      <input
        ref={input}
        id={id}
        type="text"
        spellCheck={false}
        autoComplete="off"
        placeholder="Find"
        value={s.query}
        aria-invalid={queryError(s.query, s.regex) ? true : undefined}
        className="h-6 w-44 min-w-0 bg-transparent font-mono text-xs text-fg outline-none placeholder:text-fg-muted"
        onChange={(e) => setFindQuery(tabKey, e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            findStep(tabKey, e.shiftKey ? -1 : 1);
          } else if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.metaKey) {
            e.preventDefault();
            closeFind(tabKey);
          }
        }}
      />
      <span
        data-find-counter
        role="status"
        aria-live="polite"
        className={`min-w-16 whitespace-nowrap px-1 text-right tabular-nums ${counter.tone === "danger" ? "text-danger" : "text-fg-muted"}`}
      >
        {counter.text}
      </span>
      {flag("caseSensitive", "Match case", CaseSensitive)}
      {flag("regex", "Use regular expression", Regex)}
      <IconButton size="sm" icon={ChevronUp} label="Previous match (Shift+Enter)" disabled={!s.results?.count} onClick={() => findStep(tabKey, -1)} />
      <IconButton size="sm" icon={ChevronDown} label="Next match (Enter)" disabled={!s.results?.count} onClick={() => findStep(tabKey, 1)} />
      <IconButton size="sm" icon={X} label="Close (Esc)" onClick={() => closeFind(tabKey)} />
    </div>
  );
}
