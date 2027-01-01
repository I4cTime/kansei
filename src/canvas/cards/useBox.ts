// The measured size of a card body's box: read at once and kept by a
// ResizeObserver, without waiting for a frame.
import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { chartWidthBasis } from "../model";

export type BoxSize = {
  w: number;
  h: number;
  /** The width a height in the list is taken from (chartWidthBasis). */
  basis: number;
};

export function useBox(): [RefObject<HTMLDivElement | null>, BoxSize] {
  const box = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<BoxSize>({ w: 0, h: 0, basis: 0 });
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => {
      const [w, h] = [el.clientWidth, el.clientHeight];
      setSize((s) => (s.w === w && s.h === h ? s : { w, h, basis: chartWidthBasis(s.basis, w) }));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [box, size];
}
