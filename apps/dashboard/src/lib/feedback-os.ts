export function formatFeedbackOs(os: string): string {
  if (!os) return "–";
  return /^\d/.test(os) ? `macOS ${os}` : os;
}
