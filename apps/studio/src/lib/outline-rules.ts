import { isMatchKind } from "./stream-steps.ts";

// What the explorer's edits may do with the outline of a TypeScript project: which steps move,
// where they can go, and where steps can be added, removed or copied. The edits themselves are
// made in the source (typescript-plan.ts).

export type Placement = "before" | "inside" | "after";
export type TreeNode = { kind: string; path: string[]; disabled?: "step" | "child"; canDropInside?: boolean };

/** The containers of a TypeScript flow that steps can be added to. */
const TS_CONTAINERS = ["flow", "fragment", "transaction", "parallel", "group", "repeat", "retry", "background", "if"];
/** Whether steps can be added inside a node. */
export const tsContainer = (node: TreeNode) => (TS_CONTAINERS.includes(node.kind) || isMatchKind(node.kind)) && node.canDropInside !== false && !node.disabled;
/** Kinds that are no step of a flow: they stay where they are written. */
const FIXED = ["flow", "fragment", "profile", "sharedProfile", "test", "file"];

/** What a function, or a call of one, shows as in the explorer: the one transaction or the one
 *  request it consists of, and otherwise code. Anything else shows as its own kind. */
export function lookOf(node: { kind: string; children: { kind: string; disabled?: unknown }[] }): string {
  if (node.kind !== "fragment" && node.kind !== "call") return node.kind;
  const steps = node.children.filter((child) => !child.disabled);
  return steps.length === 1 && ["transaction", "request"].includes(steps[0].kind) ? steps[0].kind : "code";
}

/** Whether a node is a step of a flow, which can be moved, removed and copied. What is part of
 *  other code says so when it is dropped. */
export function movable(node: TreeNode): boolean {
  return node.path[0] === "@ts" && !FIXED.includes(node.kind) && node.path.length > 2 && !node.path.includes("@caller") && node.disabled !== "child";
}
/** Whether `source` can be dropped `placement` `target`: inside a container, or before or after a step. */
export function accepts(source: TreeNode, target: TreeNode, placement: Placement): boolean {
  if (source.path[0] !== "@ts" || target.path[0] !== "@ts" || !movable(source)) return false;
  if (source.path.every((s, i) => target.path[i] === s)) return false;
  if (isMatchKind(source.kind)) return placement !== "inside" && target.kind === source.kind;
  if (isMatchKind(target.kind) && placement !== "inside") return false;
  return placement === "inside" ? tsContainer(target) : movable(target);
}
/** Whether steps can be added from a node: inside a container, or before or after a step. */
export function canInsert(target: TreeNode | null): boolean {
  return !!target && target.path[0] === "@ts" && (tsContainer(target) || movable(target));
}
/** Whether a node can be taken out of its file: a step. */
export const canRemove = (node: TreeNode | null): boolean => !!node && movable(node);
/** Whether a node can be copied in place: a step. */
export const canDuplicate = (node: TreeNode | null): boolean => !!node && movable(node);
