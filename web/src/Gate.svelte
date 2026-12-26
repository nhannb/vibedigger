<script lang="ts">
  import App from "./App.svelte";

  async function session() {
    const response = await fetch("/api/session", { cache: "no-store" });
    if (!response.ok) throw new Error();
    return response.json();
  }

  let check = $state(session());
  let password = $state("");
  let visible = $state(false);
  let busy = $state(false);
  let error = $state("");
  let field = $state<HTMLInputElement>();

  async function signIn(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = "";
    try {
      const response = await fetch("/api/session", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ password }),
      });
      if (response.status === 401) {
        error = "Incorrect password. Try again.";
        field?.select();
      } else if (response.ok) {
        password = "";
        visible = false;
        const state = await session();
        if (state === "locked") error = "Allow cookies for this site and try again.";
        else check = Promise.resolve(state);
      } else {
        error = "Could not sign in. Try again.";
      }
    } catch {
      error = "Could not reach vibedigger. Check your connection and try again.";
    } finally {
      busy = false;
    }
  }
</script>

{#await check}
  <div class="center" role="status">Opening library…</div>
{:then state}
  {#if state === "active" || state === "open"}
    <App canSignOut={state === "active"} />
  {:else}
    <main class="center">
      <form method="post" onsubmit={signIn}>
        <div class="record" aria-hidden="true"></div>
        <div class="sleeve">
          <div class="brand">vibedigger</div>
          <h1>Sign in to your library</h1>
          <label for="password">Password</label>
          <div class="field">
            <input
              id="password"
              name="password"
              type={visible ? "text" : "password"}
              autocomplete="current-password"
              required
              bind:this={field}
              bind:value={password}
              readonly={busy}
            />
            <button
              type="button"
              aria-label={visible ? "Hide password" : "Show password"}
              onclick={() => (visible = !visible)}
            >
              {visible ? "Hide" : "Show"}
            </button>
          </div>
          {#if error}<p role="alert">{error}</p>{/if}
          <button class="primary" disabled={busy} aria-busy={busy}>Sign in</button>
          {#if busy}<span class="hidden" role="status">Signing in…</span>{/if}
        </div>
      </form>
    </main>
  {/if}
{:catch}
  <main class="center">
    <div role="alert">
      Could not reach vibedigger. <button onclick={() => (check = session())}>Try again</button>
    </div>
  </main>
{/await}

<style>
  .center {
    min-height: 100svh;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    place-items: center;
    box-sizing: border-box;
    padding: 2rem 1rem;
  }
  form {
    width: min(100%, 26rem);
    min-width: 0;
  }
  .record {
    width: 80%;
    aspect-ratio: 1;
    margin: 0 auto -44%;
    border-radius: 50%;
    background:
      radial-gradient(
        circle closest-side,
        var(--paper) 4%,
        var(--accent-fill) 4.5% 30%,
        transparent 30.5%
      ),
      repeating-radial-gradient(circle closest-side, transparent 0 3px, var(--line) 3px 4px),
      conic-gradient(
        from 35deg,
        var(--sidebar),
        var(--raised) 10%,
        var(--sidebar) 20% 50%,
        var(--raised) 60%,
        var(--sidebar) 70%
      );
    outline: 1px solid var(--line-strong);
  }
  .sleeve {
    position: relative;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-top: 4px solid var(--accent-fill);
    border-radius: var(--radius);
    padding: clamp(1.35rem, 6vw, 2.5rem);
  }
  .brand {
    font-weight: 700;
    font-size: 2.4rem;
    letter-spacing: -0.025em;
    line-height: 1.1;
  }
  h1 {
    font-size: 1rem;
    font-weight: 400;
    color: var(--quiet);
    letter-spacing: normal;
    margin: 0.5rem 0 2rem;
  }
  label {
    font-weight: 600;
    font-size: 0.9rem;
  }
  .field {
    position: relative;
    margin-top: 0.45rem;
  }
  input,
  .primary {
    width: 100%;
    box-sizing: border-box;
    min-height: 3.1rem;
    font-size: 16px;
  }
  input {
    background: var(--paper);
    padding-right: 4.6rem;
  }
  .field button {
    position: absolute;
    right: 1px;
    top: 1px;
    bottom: 1px;
    border: 0;
    color: var(--quiet);
  }
  .primary {
    margin-top: 1.25rem;
  }
  p {
    color: var(--danger);
    margin: 0.75rem 0 0;
  }
</style>
