import type { ReactNode } from "react";
import type { DeliveryState } from "../api";

export function PageHead({
  title,
  lede,
  children,
}: {
  title: string;
  lede?: string;
  children?: ReactNode;
}) {
  return (
    <div className="page-head">
      <div>
        <h1>{title}</h1>
        {lede && <p>{lede}</p>}
      </div>
      {children}
    </div>
  );
}

// A delivery's state as a dot and a word: new mail is the accent, read mail
// an outline, acknowledged mail grey.
export function StateTag({ state }: { state: DeliveryState }) {
  return (
    <span className="state">
      <span className={`dot ${state}`} aria-hidden="true" />
      {state}
    </span>
  );
}

// EmptyState says what will live in an area, so an empty screen is never a
// mystery.
export function EmptyState({ title, body }: { title: string; body: string }) {
  return (
    <div className="empty">
      <h2>{title}</h2>
      <p>{body}</p>
    </div>
  );
}

export function ErrorLine({ error }: { error: Error | string | undefined }) {
  if (!error) return null;
  return <p className="error">{typeof error === "string" ? error : error.message}</p>;
}
