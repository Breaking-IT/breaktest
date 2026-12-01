/** A tool call of a turn; `step` orders it among the turn's messages (absent in older chats). */
export type ChatActivity = {id:string; label:string; status:string; step?:number; /** Why a refused call was refused. */ note?:string};
/** One text block of the reply as the agent wrote it, numbered like the tool calls. */
export type ChatPart = {step:number; text:string};
/** A message the user sent into the running turn; `step` once the agent read it. */
export type ChatFollowUp = {text:string; step?:number};
export type ChatTurn = {id:string; screenshot?:boolean; files?:string[]; undone?:boolean; /** Why this turn's changes cannot be undone (another chat worked on the project meanwhile). */ undoNote?:string; editError?:string; model?:string; effort?:string; prompt:string; text:string; parts?:ChatPart[]; followUps?:ChatFollowUp[]; startedAt?:number; endedAt?:number; status:'running'|'completed'|'failed'|'stopped'; error:string|null; activity:ChatActivity[]};
export type ChatState = {path:string; /** The conversation (tab) id. */ chat?:string; undoable?:string[]; agent:string; session:string|null; running:boolean; pending?:PermissionRequest[]; storageError?:string|null; turns:ChatTurn[]};
export type PermissionRequest = {id:string; tool:string; summary:string; folder:string; reason:string|null; rule:string};
export type PermissionSettings = {root:string; store:string; allow:string[]; deny:string[]; defaultDeny:string[]; builtIn:{rule:string; effect:'allow'|'deny'; note:string}[]};
export function emptyChat(path:string,agent:string,chat?:string):ChatState{return {path,chat,agent,session:null,running:false,turns:[]};}
