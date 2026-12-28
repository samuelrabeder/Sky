import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, isTauri } from "../lib/api";
import type { SessionPatch, SessionsState } from "../lib/sessions";
import type { FolderTask, TaskLevel, UndoneFile } from "../lib/types";

interface Options {
  sessions: SessionsState;
  patch: (key: string, value: SessionPatch) => void;
}

/**
 * The task folders as the backend reports them (ADR 0023). A chat only holds the id of its task and
 * for whom the user agreed to read; the level, whether it is open and the changed files always come
 * from the backend, because an emergency stop or a revoked permission changes them there.
 */
export function useTaskFolder({ sessions, patch }: Options) {
  const [tasks, setTasks] = useState<readonly FolderTask[]>([]);
  /** For callbacks that must see the newest list. */
  const known = useRef(tasks);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const seq = useRef(0);
  /** Opened by this window and not closed yet. */
  const mine = useRef(new Set<string>());

  const refresh = useCallback(async () => {
    if (!isTauri()) return;
    const mySeq = ++seq.current;
    try {
      const list = await api.folderTasks();
      if (mySeq !== seq.current) return;
      known.current = list;
      setTasks(list);
    } catch (e) {
      if (mySeq === seq.current) setError(errorMessage(e));
    }
  }, []);

  /** Runs one action of the user, then shows what the backend made of it. */
  const act = useCallback(
    async <T,>(action: () => Promise<T>): Promise<T | null> => {
      setPending(true);
      setError(null);
      try {
        return await action();
      } catch (e) {
        setError(errorMessage(e));
        return null;
      } finally {
        await refresh();
        setPending(false);
      }
    },
    [refresh],
  );

  /** Lets the user pick a folder for the chat `key`. True when one was opened. */
  const open = useCallback(
    async (key: string, providerId: string, model: string): Promise<boolean> => {
      const task = await act(() => api.folderOpen(providerId, model));
      if (!task) return false;
      mine.current.add(task.id);
      patch(key, { task: { id: task.id, providerId, model } });
      return true;
    },
    [act, patch],
  );

  /** Sets the level, and agrees that what is read goes to this provider. */
  const grant = useCallback(
    async (key: string, id: string, level: TaskLevel, providerId: string, model: string) => {
      const task = await act(() => api.folderGrant(id, level, providerId, model));
      if (task) patch(key, { task: { id, providerId, model } });
    },
    [act, patch],
  );

  const close = useCallback(
    async (id: string) => {
      mine.current.delete(id);
      await act(() => api.folderClose(id));
    },
    [act],
  );

  const undo = useCallback((id: string, path?: string): Promise<UndoneFile[] | null> => act(() => api.folderUndo(id, path)), [act]);
  const forget = useCallback((id: string) => act(() => api.folderForget(id).then(() => true)), [act]);

  /** Deletes the old file versions of every task. Rejects with the first failure, after trying all. */
  const forgetAll = useCallback(async () => {
    const results = await Promise.allSettled((await api.folderTasks()).map((t) => api.folderForget(t.id)));
    await refresh();
    const failed = results.find((r) => r.status === "rejected");
    if (failed) throw failed.reason;
  }, [refresh]);

  // A folder must not stay open for a chat that is gone (deleted, or a temporary one that was left).
  useEffect(() => {
    if (mine.current.size === 0) return;
    const used = new Set(Object.values(sessions.sessions).map((s) => s.task?.id));
    for (const id of [...mine.current]) {
      if (!used.has(id)) void close(id);
    }
  }, [sessions, close]);

  const isOpen = useCallback((id: string) => known.current.some((t) => t.id === id && t.open), []);

  return { tasks, isOpen, error, pending, refresh, open, grant, close, undo, forget, forgetAll };
}
