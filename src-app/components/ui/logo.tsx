export function Logo({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 1024 1024" aria-hidden="true" className={className}>
      <rect width="1024" height="1024" rx="192" fill="#17233b" />
      <rect x="192" y="320" width="448" height="384" rx="28" fill="#bcd7ff" />
      <rect x="704" y="192" width="128" height="640" rx="28" fill="#fff" />
    </svg>
  );
}
