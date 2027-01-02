// A document's tree as React elements (CONTRACT.md "Canvas", Documents). Links
// are no <a>: a middle click or the menu on one would take the app's own
// window to the page. Only http and https ones can be clicked, and they open
// in the browser. Images are never loaded.
import { memo, type ReactNode } from "react";
import Markdown, { type Components, type Options } from "react-markdown";
import { toastError } from "../../app/toasts";
import { cardIpc } from "../../lib/popoutIpc";
import { imageText, webLink, type MdNode } from "./markdown";

function open(url: string) {
  // By Rust, not the opener plugin: a pop-out window may not use plugins.
  cardIpc.openLink(url).catch((e) => toastError(e, "Could not open the browser"));
}

function Link({ href, children }: { href?: string; children?: ReactNode }) {
  const url = webLink(href);
  if (!url) return <>{children}</>;
  return (
    <span
      role="link"
      tabIndex={0}
      data-canvas-doc-link={url}
      title={url}
      className="cursor-pointer text-accent underline decoration-1 underline-offset-2 hover:brightness-110"
      // A drag that selects the link's text is not a click on it.
      onClick={() => window.getSelection()?.isCollapsed !== false && open(url)}
      onKeyDown={(e) => {
        if (e.key === "Enter") open(url);
      }}
    >
      {children}
    </span>
  );
}

const H = "mt-4 mb-1.5 font-semibold text-fg first:mt-0";
// A cell is as wide as its text and the table scrolls, so a date or a version stays
// whole; text longer than the maximum wraps between words.
const CELL = "max-w-[320px] border border-border px-2 py-1 align-top [overflow-wrap:break-word]";

const components: Components = {
  a: ({ href, children }) => <Link href={href}>{children}</Link>,
  img: ({ alt }) => <span className="text-fg-muted">{imageText(alt)}</span>,
  h1: ({ children }) => <h1 className={`${H} border-b border-border pb-1 text-base`}>{children}</h1>,
  h2: ({ children }) => <h2 className={`${H} text-sm`}>{children}</h2>,
  h3: ({ children }) => <h3 className={`${H} text-[13px]`}>{children}</h3>,
  h4: ({ children }) => <h4 className={`${H} text-xs`}>{children}</h4>,
  h5: ({ children }) => <h5 className={`${H} text-xs`}>{children}</h5>,
  h6: ({ children }) => <h6 className={`${H} text-xs text-fg-muted`}>{children}</h6>,
  p: ({ children }) => <p className="my-2 first:mt-0 last:mb-0">{children}</p>,
  ul: ({ children, className }) => <ul className={`my-2 ${className?.includes("contains-task-list") ? "list-none pl-1" : "list-disc pl-5"}`}>{children}</ul>,
  ol: ({ children, start }) => (
    <ol start={start} className="my-2 list-decimal pl-6">
      {children}
    </ol>
  ),
  li: ({ children }) => <li className="my-0.5 [&>ol]:my-0.5 [&>p]:my-1 [&>ul]:my-0.5">{children}</li>,
  // Only task lists make one.
  input: ({ checked }) => <input type="checkbox" checked={!!checked} disabled readOnly className="mr-1.5 align-[-2px] accent-accent" />,
  blockquote: ({ children }) => <blockquote className="mx-0 my-2 border-l-2 border-border pl-3 text-fg-muted">{children}</blockquote>,
  hr: () => <hr className="my-3 border-0 border-t border-border" />,
  pre: ({ children }) => (
    <pre className="my-2 overflow-x-auto rounded-ui border border-border bg-bg-sunken px-2.5 py-2 font-mono text-[11.5px] leading-[1.5] text-fg [&_code]:bg-transparent [&_code]:p-0 [&_code]:text-[1em] [&_code]:whitespace-pre">
      {children}
    </pre>
  ),
  code: ({ children }) => <code className="rounded-sm bg-bg-sunken px-1 py-px font-mono text-[0.92em] text-fg">{children}</code>,
  table: ({ children }) => (
    <div data-canvas-doc-table className="my-2 max-w-full overflow-x-auto">
      <table className="w-max border-collapse text-xs">{children}</table>
    </div>
  ),
  th: ({ children, style }) => (
    <th className={`${CELL} bg-bg-sunken text-left font-medium`} style={{ textAlign: style?.textAlign }}>
      {children}
    </th>
  ),
  td: ({ children, style }) => (
    <td className={CELL} style={{ textAlign: style?.textAlign }}>
      {children}
    </td>
  ),
};

/** Draws a parsed tree: react-markdown gets an empty text and this tree in place of its result. */
export const MarkdownView = memo(function MarkdownView({ tree }: { tree: MdNode }) {
  const give = () => () => tree;
  return <Markdown rehypePlugins={[give] as unknown as Options["rehypePlugins"]} components={components} children="" />;
});
