import type { ReactNode } from "react";
import type { Settings } from "../api";

function Window({ x, width, children }: { x: number; width: number; children: ReactNode }) {
  return (
    <svg x={x} width={width} height="64" overflow="visible">
      <rect width={width} height="64" rx="5" className="fill-background stroke-muted-foreground/50" />
      <path d="M5 0H14V64H5A5 5 0 0 1 0 59V5A5 5 0 0 1 5 0Z" className="fill-muted-foreground/20" />
      {children}
    </svg>
  );
}

/** Rows of a list. The second one is selected. */
function List({ x, width }: { x: number; width: number }) {
  return [0, 1, 2, 3].map((row) => (
    <g key={row} transform={`translate(${x} ${7 + row * 13})`}>
      {row === 1 && <rect x="-3" y="-3" width={width + 6} height="12" rx="2.5" className="fill-primary/20" />}
      <rect width={width * 0.85} height="2.5" rx="1" className="fill-foreground/60" />
      <rect y="4.5" width={width * 0.5} height="2" rx="1" className="fill-muted-foreground/50" />
    </g>
  ));
}

function Article({ x, width }: { x: number; width: number }) {
  return (
    <g transform={`translate(${x} 9)`}>
      <rect width={width * 0.7} height="5" rx="1.5" className="fill-primary" />
      {[1, 0.94, 1, 0.88, 1, 0.6].map((part, line) => (
        <rect key={line} y={11 + line * 6.5} width={width * part} height="2" rx="1" className="fill-muted-foreground/60" />
      ))}
    </g>
  );
}

const drawings: Record<Settings["layout"], ReactNode> = {
  // First the list, then the article in its place.
  one_list: (
    <>
      <Window x={1} width={80}><List x={21} width={52} /></Window>
      <path d="M88 32H100M96 28L100 32L96 36" fill="none" strokeWidth="1.5" className="stroke-muted-foreground" />
      <Window x={107} width={80}><Article x={23} width={48} /></Window>
    </>
  ),
  three_panes: (
    <Window x={34} width={120}>
      <List x={21} width={32} />
      <path d="M59 0V64" className="stroke-muted-foreground/40" />
      <Article x={67} width={45} />
    </Window>
  ),
};

/** Shows where an article opens. */
export const LayoutDrawing = ({ layout }: { layout: Settings["layout"] }) => (
  <svg aria-hidden viewBox="0 -1 188 66" className="w-full max-w-[220px]">{drawings[layout]}</svg>
);
