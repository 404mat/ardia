export function judgeRound({ heldPx, leftPx, hit, gapMs, innerWheels, innerScrolledPx }, { holdMs, postedPx }) {
  if (heldPx === null || heldPx > -5) return { status: "not-exercised", why: "the page didn't stretch at the band" };
  if (!innerWheels) return { status: "not-exercised", why: "the second scroll never reached the iframe" };
  if (gapMs === null || gapMs < 0 || gapMs > holdMs) {
    return { status: "not-exercised", why: `the second scroll reached the iframe ${gapMs} ms after the page's last one, outside 0 to ${holdMs} ms (Chromium's hold)` };
  }
  const problems = [];
  if (leftPx !== 0) problems.push(`the page stayed stretched by ${leftPx} px`);
  if (hit !== "band") problems.push(`a click on the drawn band reached ${hit ?? "nothing"}`);
  if (innerScrolledPx !== postedPx) problems.push(`the iframe scrolled ${innerScrolledPx} px of the ${postedPx} posted`);
  return problems.length ? { status: "failed", why: problems.join("; ") } : { status: "ok" };
}
