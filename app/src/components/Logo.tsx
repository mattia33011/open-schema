/** The open-schema symbol: two tables joined by a one-to-many relation (docs/logo.svg). */
export function Logo({ size }: { size: number }) {
  // Below 64 px the header lines and the "one" tick are dropped, as in the brand sheet.
  const small = size < 64;
  return (
    <svg viewBox="0 0 64 64" width={size} height={size} aria-hidden="true">
      <rect width="64" height="64" rx={small ? 14 : 15} fill="var(--accent)" />
      <rect x="12" y="12" width="23" height="16" rx="3" fill="#0B0D12" />
      <rect x="29" y="36" width="23" height="16" rx="3" fill="#0B0D12" />
      {!small && <path d="M12.8 18h21.4M29.8 42h21.4" stroke="var(--accent)" strokeWidth="1.6" />}
      <path d="M20 28v11a5 5 0 0 0 5 5h4" fill="none" stroke="#0B0D12" strokeWidth={small ? 5 : 3.2} strokeLinecap="round" />
      {!small && <path d="M16.5 32.5h7" stroke="#0B0D12" strokeWidth="2.4" strokeLinecap="round" />}
    </svg>
  );
}
