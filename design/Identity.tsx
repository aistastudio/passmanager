import { memo, useId } from "react";
import "./identity.css";

export function Mark({ size = 32 }: { size?: number }) {
  return (
    <svg aria-hidden="true" width={size} height={size} viewBox="0 0 40 40" fill="currentColor">
      {Array.from({ length: 12 }, (_, i) => (
        <ellipse key={i} cx="20" cy="10" rx="6" ry="10" transform={`rotate(${i * 30} 20 20)`} />
      ))}
      <path fill="var(--keyhole)" d="M17.6 21a5.4 5.4 0 1 1 4.8 0L24 29h-8z" />
    </svg>
  );
}

// Тонкие линии розетки и ключ масштабируются вместе, без растровых текстур.
export const Engraving = memo(function Engraving() {
  const id = useId();
  return (
    <svg aria-hidden="true" className="engraving" viewBox="0 0 600 500" fill="none">
      <defs>
        <pattern id={id} width="4" height="4" patternUnits="userSpaceOnUse" patternTransform="rotate(32)">
          <path d="M0 0v4" stroke="currentColor" strokeWidth="1.8" />
        </pattern>
      </defs>
      <g transform="translate(300 250)" stroke="currentColor">
        <circle r="228" strokeOpacity=".36" strokeDasharray="1 5" strokeWidth="2" />
        <circle r="215" strokeOpacity=".5" strokeWidth=".8" />
        {Array.from({ length: 72 }, (_, i) => (
          <g key={i} transform={`rotate(${i * 5})`}>
            <ellipse cy="-100" rx="62" ry="108" strokeWidth=".85" strokeOpacity=".72" />
            <ellipse cy="-68" rx="68" ry="104" strokeWidth=".75" strokeOpacity=".53" />
            <path d={i % 3 ? "M0 -216v5" : "M0 -221v10"} strokeWidth="1.1" />
          </g>
        ))}
        <circle r="106" strokeWidth="2" />
        <circle r="101" />
        {[-1, 1].map((side) => (
          <g key={side} transform={`scale(${side})`}>
            <path d="M-278 0h62M0 -242v43" />
            <path fill="currentColor" d="M-256 0q16 -1 17 -17 1 16 17 17-16 1-17 17-1-16-17-17Z" />
            <circle cy="-215" r="4" fill="var(--keyhole)" strokeWidth="2" />
          </g>
        ))}
      </g>
      <g transform="rotate(-32 300 250)" stroke="var(--graphite)" strokeWidth="3" strokeLinejoin="round">
        {[12, 0].map((offset) => (
          <g key={offset} transform={`translate(-${offset} ${offset})`} fill={offset ? "var(--graphite)" : "#f3b35c"}>
            <path d="M65 252v86h18v-20h16v20h20v-37h14v22h16v-71Z" />
            <rect x="41" y="234" width="370" height="32" rx="11" />
            <path fillRule="evenodd" d="M369 250c0-31 22-56 53-61a64 64 0 0 1 121 13c55 19 55 77 0 96a64 64 0 0 1-121 13c-31-5-53-30-53-61Zm33 0c0 20 20 33 43 29 10 54 74 47 69-5 46 2 46-50 0-48 5-52-59-59-69-5-23-4-43 9-43 29Z" />
          </g>
        ))}
        <g strokeWidth="1.5">
          <path fill={`url(#${id})`} d="M66 268h82v12H66zm5 27h6v37h-6zm34 0h7v37h-7zm-63-42h327v11H45Z" />
          <path d="M50 249h324M67 286h82M55 240h312" />
          <path stroke="#ffedbc" strokeWidth="5" d="M54 244h308" />
          <path d="M381 250c0-28 25-48 50-48 18-56 94-50 100 9 50 9 50 69 0 78-6 59-82 65-100 9-25 0-50-20-50-48Z" />
          <path stroke="#ffedbc" strokeWidth="4" d="M377 246q4-43 50-51c21-58 100-48 109 10q30 10 31 39" />
          <path strokeWidth="6" strokeDasharray="1.5 2" d="M407 220q18-12 33-7c11-53 83-47 82 5q33 0 33 32M378 262q8 35 50 42c27 55 102 45 109-10q34-10 34-44" />
          <path fill="var(--graphite)" d="m481 143 7 11-7 11-7-11Zm0 192 7 11-7 11-7-11Zm79-85 7-10 7 10-7 10Z" />
        </g>
        {[52, 154, 311, 354].map((x) => (
          <g transform={`translate(${x} 250)`} key={x}>
            <rect x="-7" y="-22" width="14" height="44" rx="5" fill="#ffdc96" />
            <path strokeWidth="1.5" d="M-6 5H6M-6 9H6M-6 13H6M-6 17H6M-6 -14H6" />
          </g>
        ))}
        <path fill="#f3b35c" d="M326 231q11-32 21 0v38q-10 32-21 0Z" />
        <path strokeWidth="1.6" d="M332 224v52m5-54v56m5-54v52" />
      </g>
    </svg>
  );
});
