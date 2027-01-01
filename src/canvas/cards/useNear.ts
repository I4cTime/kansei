// Whether a card body in the list is close enough to be seen soon, so that
// fifty cards are not fifty drawn bodies.
import { useLayoutEffect, useState, type RefObject } from "react";

/** True while the box is within one viewport of the visible part of the list around it; false without a list. */
export function useNear(box: RefObject<HTMLElement | null>): boolean {
  const [near, setNear] = useState(false);
  useLayoutEffect(() => {
    const el = box.current;
    const list = el?.closest("[data-canvas-list]");
    if (!el || !list) return;
    // At once, without waiting for a frame; the observer follows.
    const [a, b] = [el.getBoundingClientRect(), list.getBoundingClientRect()];
    setNear(a.bottom >= b.top - b.height && a.top <= b.bottom + b.height);
    const io = new IntersectionObserver((seen) => setNear(seen[seen.length - 1].isIntersecting), { root: list, rootMargin: "100% 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [box]);
  return near;
}
