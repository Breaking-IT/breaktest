// The questions Studio asks before something it cannot take back, in its own dialog rather
// than the system's: a window's root renders `<ConfirmDialog confirmation={appConfirmation} />`
// once, and `confirmInApp` (the backend's `confirm`) awaits the answer: true when the person
// confirms; false when they cancel, press Escape or click outside. One question at a time: a
// question asked while another is open waits its turn.

export type ConfirmRequest = {
  title: string;
  /** What confirming does, below the title; blank lines start new paragraphs. */
  message?: string;
  /** Lines listed under the message: the files, tests or entries it touches. */
  details?: string[];
  /** The confirming button's label; "OK" when not given. */
  confirm?: string;
  /** The cancelling button's label; "Cancel" when not given. */
  cancel?: string;
  /** The confirming button in the colour of a destructive action. */
  danger?: boolean;
};

/** A request for a question written as one text: its first sentence that asks (ends in `?`)
 *  is the title, the rest the message. A text that asks nothing is the title whole. */
export function toRequest(question: string | ConfirmRequest): ConfirmRequest {
  if (typeof question !== "string") return question;
  const text = question.trim();
  const end = /^[^\n?]*\?/.exec(text);
  if (!end) return { title: text };
  const message = text.slice(end[0].length).trim();
  return message ? { title: end[0].trim(), message } : { title: end[0].trim() };
}

/** Before deleting recordings no request uses. */
export function unusedRecordingsQuestion(count: number): ConfirmRequest {
  const what = count === 1 ? "recording" : `${count} recordings`;
  return {
    title: `Delete ${count === 1 ? "1 recording" : what} that no request uses?`,
    message: "Undo in the editor does not bring a recording back.",
    confirm: "Delete",
    danger: true,
  };
}

/** Before deleting project files and folders (`paths`, a folder ending in `/`); `unsaved` are
 *  files open with edits that go with them. */
export function deleteEntriesQuestion(paths: string[], folders: boolean, unsaved: string[]): ConfirmRequest {
  const notes = [
    folders ? "Folders are deleted with everything in them." : "",
    unsaved.length ? `Unsaved changes to ${unsaved.join(", ")} will be lost.` : "",
    "This cannot be undone.",
  ].filter(Boolean);
  return {
    title: paths.length > 1 ? `Delete these ${paths.length} entries?` : paths[0].endsWith("/") ? `Delete the folder ${paths[0].slice(0, -1)}?` : `Delete ${paths[0]}?`,
    message: notes.join(" "),
    details: paths.length === 1 ? undefined : paths,
    confirm: "Delete",
    danger: true,
  };
}

export class Confirmation {
  #request: ConfirmRequest | null = null;
  #resolve: ((ok: boolean) => void) | null = null;
  #waiting: { request: ConfirmRequest; resolve: (ok: boolean) => void }[] = [];
  #listeners = new Set<(request: ConfirmRequest | null) => void>();

  /** The question shown, null when none. */
  get request() { return this.#request; }

  /** Calls `listener` with the question now and whenever it changes; returns the unsubscribe. */
  subscribe(listener: (request: ConfirmRequest | null) => void): () => void {
    this.#listeners.add(listener);
    listener(this.#request);
    return () => this.#listeners.delete(listener);
  }

  /** Shows the question, or queues it after the questions still open or waiting. */
  ask(question: string | ConfirmRequest): Promise<boolean> {
    const request = toRequest(question);
    return new Promise((resolve) => {
      if (this.#resolve) this.#waiting.push({ request, resolve });
      else {
        this.#resolve = resolve;
        this.#show(request);
      }
    });
  }

  /** Answers the question shown, then shows the next one waiting. */
  answer(ok: boolean) {
    const resolve = this.#resolve;
    const next = this.#waiting.shift();
    this.#resolve = next?.resolve ?? null;
    this.#show(next?.request ?? null);
    resolve?.(ok);
  }

  #show(request: ConfirmRequest | null) {
    this.#request = request;
    for (const listener of this.#listeners) listener(request);
  }
}

/** The window's question, shown by the ConfirmDialog its root renders. */
export const appConfirmation = new Confirmation();

export const confirmInApp = (question: string | ConfirmRequest) => appConfirmation.ask(question);
