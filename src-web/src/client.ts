import { startClient } from "./enhance.ts";

startClient(document, navigator, fetch.bind(globalThis));
