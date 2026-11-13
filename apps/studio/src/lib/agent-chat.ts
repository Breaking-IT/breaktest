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
