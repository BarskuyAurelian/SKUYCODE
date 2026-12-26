---
name: solidjs
description: "Use when writing or debugging SolidJS or SolidStart code — createSignal, createMemo, createEffect, stores with createStore and produce, Show/For/Index/Switch control flow, props reactivity (never destructure, use splitProps and mergeProps), Suspense, Solid Router query/createAsync/action, and SolidStart v2 on Vite with server functions."
license: MIT
---

# SolidJS

Makes the agent write SolidJS with fine-grained reactivity intact: components that run once,
props read lazily, control-flow components instead of early returns, stores for nested state,
and SolidStart data loading through `query`, `createAsync` and `action`.

## When to Use This Skill
- Building components, stores or context in a SolidJS app
- Debugging "the UI does not update" (lost reactivity, destructured props, early returns)
- Porting React code to Solid (hooks → primitives, `map` → `<For>`)
- Adding routes, data loading and form actions in SolidStart
- Upgrading a SolidStart 1.x (Vinxi) app to SolidStart v2 (Vite)

For React-specific patterns see `react-patterns`; for HTTP caching see `caching-strategies`.

## Versions
As of October 2026: `solid-js` 1.9 is stable; Solid 2.0 is a release candidate on the `next`
tag with a new reactive core — do not adopt it unless the project already depends on it.
SolidStart v2 (`@solidjs/start` 2.x, stable since August 2026) targets Solid 1.9, replaces Vinxi
with Vite 8's Environment API, and needs Node.js 24+. `@solidjs/router` is at 1.x.

## Mental Model
- A component function runs **once**. Only the reactive expressions inside JSX, memos and
  effects re-run. Code at the top of a component is setup, not render.
- Reading a signal (`count()`) inside a tracking scope subscribes to it. Reading it outside
  (in setup, in an event handler, after an `await`) does not.
- Props are getters. `props.name` is reactive where it is read; `const { name } = props` reads
  once and freezes the value.

| Need | Use | Why |
|---|---|---|
| Single value | `createSignal` | Cheapest primitive |
| Derived value used in several places | `createMemo` | Caches; a plain function re-computes each read |
| Nested object or list you update in place | `createStore` + `produce`/path setters | Per-property tracking |
| Replace a whole list from the server | `reconcile(next)` in the store setter | Keeps unchanged rows' identity |
| Side effect (DOM, logging, sync to storage) | `createEffect` | Never use it to set other signals you could derive |
| Async data | `createAsync` (router) or `createResource` | Integrates with `<Suspense>` |

## Components and Props
```tsx
import { createSignal, createMemo, splitProps, mergeProps, Show, For, type JSX } from 'solid-js';

type ButtonProps = JSX.ButtonHTMLAttributes<HTMLButtonElement> & { variant?: 'primary' | 'ghost' };

export function Button(props: ButtonProps) {
  const merged = mergeProps({ variant: 'primary' as const }, props); // defaults stay reactive
  const [local, rest] = splitProps(merged, ['variant', 'class']);    // never destructure
  return <button class={`btn btn-${local.variant} ${local.class ?? ''}`} {...rest} />;
}

export function TaskList(props: { tasks: { id: string; title: string; done: boolean }[] }) {
  const [showDone, setShowDone] = createSignal(false);
  const visible = createMemo(() => props.tasks.filter((t) => showDone() || !t.done));
  return (
    <Show when={visible().length > 0} fallback={<p>No tasks</p>}>
      <label><input type="checkbox" checked={showDone()} onChange={(e) => setShowDone(e.currentTarget.checked)} /> Show done</label>
      <ul>
        <For each={visible()}>{(task) => <li classList={{ done: task.done }}>{task.title}</li>}</For>
      </ul>
    </Show>
  );
}
```
- `<For>` keys by reference (item is a value, index is a signal); `<Index>` keys by position (item
  is a signal) — use it for primitive arrays or fixed-length inputs.
- `<Show when={user()}>{(u) => <p>{u().name}</p>}</Show>` narrows a nullable value.
- Use `<Switch>/<Match>` for multiple branches, `<Dynamic component={...}>` for runtime components.
- Refs: `let input!: HTMLInputElement; <input ref={input} />`, read it in `onMount`.
- `onClick` uses delegated events; `on:click` attaches a native listener directly.

## Stores
```ts
import { createStore, produce, reconcile } from 'solid-js/store';

const [state, setState] = createStore({ tasks: [] as { id: string; title: string; done: boolean }[] });

setState('tasks', (t) => t.id === id, 'done', (d) => !d);               // path setter
setState(produce((s) => { s.tasks.push({ id: crypto.randomUUID(), title, done: false }); }));
setState('tasks', reconcile(await fetchTasks()));                        // diff a fresh list in
```
Pass `state.tasks` (the proxy) down, never a spread copy — spreading reads every field once
and the child loses tracking.

## SolidStart Routes, Queries and Actions
```tsx
// src/routes/tasks.tsx
import { Suspense, For, Show } from 'solid-js';
import { query, createAsync, action, useSubmission, redirect, type RouteDefinition } from '@solidjs/router';
import { getSessionUser, db } from '~/lib/server';

const getTasks = query(async () => {
  'use server';
  const user = await getSessionUser();
  if (!user) throw redirect('/login');
  return db.tasks.list(user.id);
}, 'tasks');

const addTask = action(async (form: FormData) => {
  'use server';
  const user = await getSessionUser();
  const title = String(form.get('title') ?? '').trim();
  if (!user) throw redirect('/login');
  if (!title) throw new Error('Title is required');
  await db.tasks.create(user.id, title);       // queries revalidate after the action
}, 'addTask');

export const route = { preload: () => getTasks() } satisfies RouteDefinition;

export default function Tasks() {
  const tasks = createAsync(() => getTasks());
  const submission = useSubmission(addTask);
  return (
    <main>
      <form action={addTask} method="post">
        <label for="title">New task</label>
        <input id="title" name="title" required />
        <button disabled={submission.pending}>Add</button>
        <Show when={submission.error}>{(err) => <p role="alert">{err().message}</p>}</Show>
      </form>
      <Suspense fallback={<p>Loading…</p>}>
        <ul><For each={tasks()}>{(t) => <li>{t.title}</li>}</For></ul>
      </Suspense>
    </main>
  );
}
```

## SolidStart v2 Setup
```ts
// vite.config.ts (replaces app.config.ts)
import { defineConfig } from 'vite';
import { nitro } from 'nitro/vite';
import { solidStart } from '@solidjs/start/config';

export default defineConfig({ plugins: [solidStart(), nitro()] });
```
- Scripts become `vite dev`, `vite build`, `vite preview`; set `"engines": { "node": ">=24" }`.
- Import HTTP helpers from `@solidjs/start/http` (not `vinxi/http`) and middleware from
  `@solidjs/start/middleware`; add `@solidjs/start/env` to tsconfig `types`.
- Serialization defaults to JSON in v2; set `serialization: { mode: 'js' }` only if you relied on v1 behaviour.

## Rules
- Never destructure props or store values in a component body; use `splitProps`/`mergeProps`.
- Never early-`return` different JSX based on a signal; wrap the branch in `<Show>`/`<Switch>`.
- Derive with `createMemo` or plain functions; do not mirror state with `createEffect` + setter.
- Read signals before `await` inside async work, or pass them as arguments.
- Mark every server function with `'use server'` and authorize inside it — it is a public endpoint.
- Use `<For>`/`<Index>` instead of `array.map` for lists that change.

## Common Mistakes
- **Value never updates**: props were destructured or a signal was called in setup; read it in JSX or a memo.
- **Component "renders" once then freezes**: early return on `if (!data())`; use `<Show>`.
- **Infinite loop in an effect**: the effect writes a signal it reads; use `createMemo` or `untrack`.
- **List re-creates every row**: data from the server replaced the array; use `reconcile` or keyed `<For>`.
- **Server code leaks into the client bundle**: the function lacks `'use server'` or imports a server module at the top of a shared file.
- **SolidStart v2 build fails on Node 22**: v2 requires Node.js 24 or newer.

## Verify
- `npx tsc --noEmit` and `npm run build` pass.
- In the browser, toggle state and confirm only the affected text nodes change (DevTools →
  Elements flashes), not whole subtrees.
- Submit the form with JavaScript disabled: the action still runs and the list updates.
- Component tests with `@solidjs/testing-library` + Vitest; see `vitest-testing`.
