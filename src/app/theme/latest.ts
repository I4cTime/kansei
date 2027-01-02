/**
 * A function that sends the current value, one send at a time: calls during a
 * send make one more after it, with the value of that moment. So the last value
 * to arrive is the latest one, and a burst is two sends at most. A failed send
 * is dropped.
 */
export function sendLatest<T>(read: () => T, send: (value: T) => Promise<unknown>): () => void {
  let sending = false;
  let again = false;
  return async () => {
    again = true;
    if (sending) return;
    sending = true;
    while (again) {
      again = false;
      try {
        await send(read());
      } catch {
        // The next change sends again.
      }
    }
    sending = false;
  };
}
