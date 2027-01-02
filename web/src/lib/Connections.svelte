<!-- Where downloads come from. The server's settings are the defaults, and what
     is saved here takes their place. A saved key is never sent back. -->
<script lang="ts">
  import { call, get, send, type Connections, type ConnectionId } from "./api.ts";
  import { changes } from "./changes.ts";

  /** The services whose form holds something that its own Save has not sent. */
  let { typed = $bindable([]) }: { typed?: string[] } = $props();

  interface Field {
    name: string;
    label: string;
    secret?: boolean;
    /** Few people change it. */
    extra?: boolean;
  }

  const services: { id: ConnectionId; title: string; hint: string; fields: Field[] }[] = [
    {
      id: "slskd",
      title: "Soulseek",
      hint: "Songs come from Soulseek through slskd. Your Soulseek account is set in slskd itself.",
      fields: [
        { name: "url", label: "slskd address" },
        { name: "api_key", label: "API key", secret: true },
      ],
    },
    {
      id: "prowlarr",
      title: "Torrent search",
      hint: "Torrents need Prowlarr and qBittorrent.",
      fields: [
        { name: "url", label: "Prowlarr address" },
        { name: "api_key", label: "API key", secret: true },
      ],
    },
    {
      id: "qbittorrent",
      title: "Torrent client",
      hint: "Leave the user name and password empty if qBittorrent asks for none.",
      fields: [
        { name: "url", label: "qBittorrent address" },
        { name: "username", label: "User name" },
        { name: "password", label: "Password", secret: true },
        { name: "category", label: "Category", extra: true },
        { name: "path", label: "Download folder, as qBittorrent sees it", extra: true },
        { name: "local_path", label: "The same folder, as vibedigger sees it", extra: true },
      ],
    },
  ];

  let connections = $state<Connections>();
  let forms = $state<Record<string, Record<string, string>>>({});
  let messages = $state<Record<string, string>>({});
  let busy = $state("");
  let failure = $state("");

  $effect(() => {
    typed = services
      .filter(({ id }) => {
        const service = connections?.services.find((one) => one.id === id);
        return service && changes(service.values, forms[id] ?? {}).length > 0;
      })
      .map(({ title }) => title);
  });

  /** Fills the forms with what is in use. Only the named one, if any. */
  async function read(only?: ConnectionId) {
    const answer = await get<Connections>("connections");
    for (const service of answer.services) {
      if (!only || service.id === only) forms[service.id] = { ...service.values };
    }
    connections = answer;
  }

  $effect(() => {
    read().catch((reason: Error) => (failure = reason.message));
  });

  async function change(id: ConnectionId, action: () => Promise<string>) {
    busy = id;
    messages[id] = "";
    try {
      const message = await action();
      await read(id);
      messages[id] = message;
    } catch (reason) {
      messages[id] = (reason as Error).message;
    }
    busy = "";
  }

  function save(event: Event, id: ConnectionId) {
    event.preventDefault();
    change(id, async () => {
      // An empty field is sent too: it goes back to the default.
      const answer = await call<{ message: string }>("PUT", `connections/${id}`, forms[id]);
      return answer.message;
    });
  }

  function reset(id: ConnectionId) {
    change(id, async () => {
      await send("DELETE", `connections/${id}`);
      return "Back to the server’s settings.";
    });
  }
</script>

{#snippet input(id: ConnectionId, field: Field, isSet: boolean)}
  <p>
    <label>
      {field.label}
      <input
        type={field.secret ? "password" : "text"}
        bind:value={forms[id][field.name]}
        placeholder={field.secret && isSet ? "Set. Leave empty to keep it" : ""}
        autocomplete={field.secret ? "new-password" : "off"}
        spellcheck="false"
        disabled={!connections?.can_change}
      />
    </label>
  </p>
{/snippet}

{#if connections}
  <p class="quiet">
    {#if connections.can_change}
      What you save here replaces the server’s settings, without a restart. Empty a field to go
      back.
    {:else}
      To change these here, set VIBEDIGGER_PASSWORD first. Without one, anyone who reaches this page
      could change them.
    {/if}
  </p>
  {#each services as service (service.id)}
    {const state = $derived(connections.services.find((one) => one.id === service.id))}
    {#if state}
      <form onsubmit={(event) => save(event, service.id)}>
        <h2>{service.title}</h2>
        <p class="quiet">{service.hint}</p>
        {#each service.fields.filter((field) => !field.extra) as field (field.name)}
          {@render input(service.id, field, state.secrets_set.includes(field.name))}
        {/each}
        {#if service.fields.some((field) => field.extra)}
          <details>
            <summary>More</summary>
            {#each service.fields.filter((field) => field.extra) as field (field.name)}
              {@render input(service.id, field, false)}
            {/each}
          </details>
        {/if}
        {#if state.problem}
          <p role="alert">{state.problem}</p>
        {/if}
        {#if connections.can_change}
          <p>
            <button type="submit" class="primary" disabled={busy !== ""}>Save</button>
            {#if state.is_changed}
              <button type="button" disabled={busy !== ""} onclick={() => reset(service.id)}>
                Use server settings
              </button>
            {/if}
            <span role="status">{messages[service.id] ?? ""}</span>
          </p>
        {/if}
      </form>
    {/if}
  {/each}
{:else if failure}
  <p role="alert">{failure}</p>
{/if}

<style>
  h2 {
    margin: 2rem 0 0.5rem;
  }
  p {
    margin: 0.6rem 0;
  }
  input {
    display: block;
    width: min(26rem, 100%);
    box-sizing: border-box;
    margin-top: 0.35rem;
  }
  summary {
    cursor: pointer;
    padding: 0.35rem 0;
  }
</style>
