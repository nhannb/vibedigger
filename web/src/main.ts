import { mount } from "svelte";

import App from "./App.svelte";
import "./app.css";
import { savedTheme, useTheme } from "./lib/theme.ts";

useTheme(savedTheme());

mount(App, { target: document.body });
