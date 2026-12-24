// The edits sent to the engine so far. What was asked before the last one is
// out of date once it is answered, and that edit shows the build again.

let sent = 0;

export function editSent() {
  sent++;
}

// Whether no edit was sent since this call
export function sinceNow(): () => boolean {
  const then = sent;
  return () => sent === then;
}
