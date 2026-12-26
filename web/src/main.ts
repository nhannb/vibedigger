import { mount } from "svelte";

import Gate from "./Gate.svelte";
import "./app.css";
import { savedTheme, useTheme } from "./lib/theme.ts";

useTheme(savedTheme());

mount(Gate, { target: document.body });
