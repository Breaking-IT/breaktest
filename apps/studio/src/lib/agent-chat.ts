/** `path` is the plan; `file` the file of it the edit is for (the one in the editor). */
export type AgentEdit = {id:string; path:string; file?:string; expected:string; text:string};
export type ChatTurn = {id:string; prompt:string; text:string; status:'running'|'completed'|'failed'|'stopped'; error:string|null; activity:{id:string;label:string;status:string}[]};
export type ChatState = {path:string; agent:string; session:string|null; running:boolean; storageError?:string|null; turns:ChatTurn[]};
/** The live buffer wins over an agent's stale view, including edits that have not been published yet. */
export function applyAgentEdit(path:string|null,text:string,edit:AgentEdit,file:string|null=path):string {
  if(edit.path!==path || (edit.file??edit.path)!==file || edit.expected!==text) throw new Error('The document changed; reopen it before editing.');
  return edit.text;
}
export function emptyChat(path:string,agent:string):ChatState{return {path,agent,session:null,running:false,turns:[]};}

/** After the agent saved `files` of the project: the waiting buffers of other files with no
 * changes of their own are read again, so they show what is on disk now. A buffer is never
 * dropped, as the screens of other files read the plan's text from it; one that can no
 * longer be read keeps its text. Buffers with unsaved changes stay as they are. */
export async function reloadSaved(others: Record<string, {text:string; saved:string}>, files: string[], read: (file:string) => Promise<string>): Promise<void> {
  await Promise.all(files.map(async (file) => {
    const buffer = others[file];
    if (!buffer || buffer.text !== buffer.saved) return;
    let fresh: string;
    try { fresh = await read(file); } catch { return; }
    // Typed into meanwhile: the typing wins.
    const now = others[file];
    if (now && now.text === now.saved) others[file] = {text: fresh, saved: fresh};
  }));
}
