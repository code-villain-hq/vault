import { afterEach, expect, test } from "bun:test";
import { SCENARIOS } from "../src/__mock__/world";
import { api } from "../src/lib/api";
import { useStore } from "../src/store";

// Through `api`, not mockIPC: other tests in the run replace its functions.
const { settings, agents } = SCENARIOS.busy();
const before = useStore.getState();
const priorApi = { ...api };

afterEach(() => {
  Object.assign(api, priorApi);
  useStore.setState(before, true);
});

test("the installed agents arrive while the tasks are still being read", async () => {
  api.getSettings = async () => settings;
  api.listProjects = async () => [];
  api.listTasks = () => new Promise(() => {});
  api.listPanes = async () => [];
  api.waitingPanes = async () => [];
  api.cursorIdeInstalled = async () => false;
  api.listAgents = async () => agents;
  useStore.setState({ agents: [] });

  void useStore.getState().refreshAll();
  await Bun.sleep(10);

  expect(useStore.getState().agents).toEqual(agents);
});
