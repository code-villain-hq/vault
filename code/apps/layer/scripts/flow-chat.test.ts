import { describe, expect, test } from "bun:test";
import { CHAT_TASK_ID, isFlowChat, setFlowRooms } from "../src/lib/derive";
import { listedWaiting } from "../src/lib/lair";

const room = "/Users/you/.villain-worktrees/_chat";

describe("a flow's chat (FLOW-13)", () => {
  test("is a chat in a flow's room", () => {
    expect(isFlowChat({ task_id: CHAT_TASK_ID, cwd: `${room}/flow-1a2b3c4d` })).toBe(true);
  });

  test("is not an ordinary chat, the Henchman or a task's pane", () => {
    expect(isFlowChat({ task_id: CHAT_TASK_ID, cwd: `${room}/1a2b3c4d` })).toBe(false);
    expect(isFlowChat({ task_id: CHAT_TASK_ID, cwd: `${room}/henchman` })).toBe(false);
    expect(isFlowChat({ task_id: "t-login", cwd: `${room}/flow-1a2b3c4d` })).toBe(false);
    expect(isFlowChat({ task_id: CHAT_TASK_ID, cwd: null })).toBe(false);
  });

  test("is a chat from the Chat tab once a flow names its room", () => {
    const chat = { task_id: CHAT_TASK_ID, cwd: `${room}/1a2b3c4d` };
    setFlowRooms([{ chat: "1a2b3c4d" }, { chat: null }]);
    expect(isFlowChat(chat)).toBe(true);
    expect(listedWaiting([chat], CHAT_TASK_ID)).toEqual([]);
    setFlowRooms([]);
    expect(isFlowChat(chat)).toBe(false);
  });

  test("is not listed among the chats while it waits to be opened", () => {
    const waiting = ["1a2b3c4d", "flow-1a2b3c4d", "henchman"].map((name) => ({
      task_id: CHAT_TASK_ID,
      cwd: `${room}/${name}`,
    }));
    expect(listedWaiting(waiting, CHAT_TASK_ID)).toEqual([waiting[0]]);
  });
});
