export type ChatTurn = {id:string; screenshot?:boolean; files?:string[]; undone?:boolean; editError?:string; model?:string; effort?:string; prompt:string; text:string; status:'running'|'completed'|'failed'|'stopped'; error:string|null; activity:{id:string;label:string;status:string;note?:string}[]};
export type PermissionRequest = {id:string; tool:string; summary:string; folder:string; reason:string|null; rule:string};
export type PermissionSettings = {root:string; store:string; allow:string[]; deny:string[]; defaultDeny:string[]; builtIn:{rule:string; effect:'allow'|'deny'; note:string}[]};
export type ChatState = {path:string; undoable?:string[]; agent:string; session:string|null; running:boolean; pending?:PermissionRequest[]; storageError?:string|null; turns:ChatTurn[]};
export function emptyChat(path:string,agent:string):ChatState{return {path,agent,session:null,running:false,turns:[]};}
