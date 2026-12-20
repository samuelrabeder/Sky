export interface CancelOptions {
  /** Extra attempts after the first one. */
  retries?: number;
  intervalMs?: number;
  /** Injectable for tests. */
  sleep?: (ms: number) => Promise<void>;
}

const defaultSleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/**
 * Asks the backend to cancel a request. The backend answers `false` when it does not (yet)
 * know the request, which happens when Stop is pressed before the chat command registered
 * itself. While the request is still active that is retried a few times. Rejections count
 * as a failed attempt; this function itself never rejects.
 *
 * @returns whether the backend acknowledged the cancellation.
 */
export async function cancelWithRetry(
  cancel: () => Promise<boolean>,
  isActive: () => boolean,
  { retries = 5, intervalMs = 50, sleep = defaultSleep }: CancelOptions = {},
): Promise<boolean> {
  const attempt = async () => {
    try {
      return await cancel();
    } catch {
      return false;
    }
  };
  let acknowledged = await attempt();
  for (let n = 0; !acknowledged && n < retries && isActive(); n++) {
    await sleep(intervalMs);
    if (!isActive()) break;
    acknowledged = await attempt();
  }
  return acknowledged;
}
