/** The open-schema symbol: two interlocking schemas, teal and amber (docs/logo.svg). */
export function Logo({ size }: { size: number }) {
  return (
    <svg viewBox="0 0 64 64" width={size} height={size} aria-hidden="true">
      <rect width="64" height="64" rx="15" fill="#0B0D12" />
      <rect x="8" y="8" width="35" height="35" rx="10" fill="#2DD4BF" />
      <rect x="21" y="21" width="35" height="35" rx="10" fill="#F5A524" />
      <rect x="21" y="21" width="22" height="22" rx="6" fill="#0B0D12" />
    </svg>
  );
}
