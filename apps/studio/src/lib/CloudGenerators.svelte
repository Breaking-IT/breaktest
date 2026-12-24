<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { startupProgress } from "./cloud-startup.ts";
  import RegionMap from "./RegionMap.svelte";
  import { estimate, regions, softwareRate, usd } from "./cloud-pricing.ts";
  import { tick } from "svelte";
  import type { GeneratorSession } from "./generators.svelte";
  import { groupKey, profileKey, restoreGroup, type Credentials, type GroupList, type SecurityGroup } from "./cloud-preferences.ts";
  let {session, listOnly=false, onfinish}:{session:GeneratorSession; listOnly?:boolean; onfinish?:()=>void}=$props();
  const cloud=$derived(session.cloud);
  const region=$derived(regions.find(r=>r.id===cloud.region)!);
  let confirm=$state("");
  let profiles=$state<string[]>([]);
  let loading=$state(false);
  let profileError=$state("");
  let testing=$state(false);
  let group=$state("");
  let groups=$state<SecurityGroup[]>([]);
  let groupStorageKey=$state("");
  let groupError=$state("");
  let loadingGroups=$state(false);
  let reload=$state(0);
  const selectedGroup=$derived(groups.find(g=>g.id===group));
  const usable=$derived(groups.filter(g=>!g.problem));
  const blocked=$derived(groups.filter(g=>g.problem));
  type Identity = {
    account: string;
    arn: string;
    ami: string | null;
    listing: string | null;
    subscription: { status:"private"|"active"|"required"|"pending"|"denied"|"error"; message?:string };
  };
  let identity=$state<Identity>();
  let linkError=$state("");
  let copied=$state(false);
  const status=$derived(identity?.subscription.status);
  const allowed=$derived(status==="private" || status==="active");
  const costs=$derived(allowed && cloud.validCount && cloud.count
    ? estimate(cloud.size,cloud.count,status==="active",cloud.region) : undefined);
  async function listingAction(copy:boolean) {
    if (!identity?.listing) return;
    linkError="";
    try {
      if (copy) {
        await navigator.clipboard.writeText(identity.listing);
        copied=true;
      } else await invoke("open_help_link",{link:"awsMarketplace"});
    } catch(e) { linkError=String(e); }
  }
  let testError=$state("");
  const credentials=$derived<Credentials>({profile:cloud.profile,region:cloud.region});
  const ready=$derived(!loading && profiles.includes(credentials.profile));
  const locked=$derived(!!cloud.pending || session.busy || cloud.stopping || testing);

  const ami=$derived(identity?.ami);
  let imageChanged=$state(false);
  let sso=$state<boolean | null>(null);
  let setupError=$state("");
  const profileArg=$derived(/^[a-zA-Z0-9_.@+=,-]+$/.test(cloud.profile) && !cloud.profile.startsWith("-") ? cloud.profile : "");
  $effect(()=>{
    if (listOnly) return;
    const profile=ready ? credentials.profile : null;
    let cancelled=false;
    sso=null;
    setupError="";
    invoke<{sso:boolean|null}>("cloud_setup",{profile}).then(setup=>{
      if (cancelled) return;
      sso=setup.sso;
    }).catch(e=>{if (!cancelled) setupError=String(e)});
    return ()=>{cancelled=true};
  });

  function clearTest() {
    copied=false;
    linkError="";
    imageChanged=false;
    identity=undefined;
    testError="";
  }

  async function refreshProfiles() {
    loading=true;
    profileError="";
    clearTest();
    try {
      profiles=await invoke<string[]>("cloud_profiles");
      if (!profiles.includes(cloud.profile)) cloud.profile="";
    } catch (e) {
      profiles=[];
      profileError=String(e);
    } finally {
      loading=false;
    }
  }

  // Fetch only in the launch form.
  $effect(()=>{
    if (!listOnly) void refreshProfiles();
  });
  $effect(()=>{
    void credentials;
    clearTest();
  });

  // An old lookup must never populate the dropdown after a profile change.
  $effect(()=>{
    if (listOnly) return;
    const connection=credentials;
    void reload;
    group="";
    groups=[];
    groupError="";
    groupStorageKey="";
    loadingGroups=ready;
    if (!ready) return;
    let cancelled=false;
    const timer=setTimeout(async()=>{
      try {
        const list=await invoke<GroupList>("cloud_groups",{credentials:connection});
        if (cancelled) return;
        const key=groupKey(connection,list.scope);
        groupStorageKey=key;
        groups=list.groups;
        group=restoreGroup(list.groups,localStorage.getItem(key) ?? "");
      } catch(e) {
        if (!cancelled) groupError=String(e);
      } finally {
        if (!cancelled) loadingGroups=false;
      }
    }, 0);
    return ()=>{cancelled=true;clearTimeout(timer)};
  });

  async function createGroup() {
    const key=groupStorageKey;
    const created=await cloud.createGroup(credentials);
    if (!created || key!==groupStorageKey) return;
    groups=[created,...groups];
    group=created.id;
    localStorage.setItem(key,created.id);
  }

  async function testConnection() {
    if (!ready || locked) return;
    if (step==="Connection") clearTest();
    testError="";
    testing=true;
    const connection=credentials;
    try {
      const result=await invoke<Identity>("cloud_test_connection",{credentials:connection});
      if (connection!==credentials) return;
      identity=result;
      localStorage.setItem("bt-aws-region",connection.region);
      if (groupError) reload++;
    } catch (e) {
      testError=String(e);
    } finally {
      testing=false;
    }
  }
  const titles={
    Connection:"Connect to AWS", Subscription:"AWS Marketplace subscription",
    Generators:"Configure load generators", Review:"Review your launch",
  };
  type DraftStep=keyof typeof titles;
  let draftStep=$state<DraftStep>("Connection");
  const step=$derived(cloud.batch ? "Startup" : draftStep);
  const progress=$derived(cloud.batch && startupProgress(cloud.batch,cloud.machines,id=>!!cloud.peer(id)));
  let title = $state<HTMLHeadingElement>();
  let docsError=$state("");
  const steps=$derived(step==="Subscription" || (identity && !allowed)
    ? ["Connection","Subscription","Generators","Review","Startup"]
    : ["Connection","Generators","Review","Startup"]);
  const stepIndex=$derived(steps.indexOf(step));
  const validGroup=$derived(!loadingGroups && (groupError ? /^sg-(?:[0-9a-f]{8}|[0-9a-f]{17})$/.test(group.trim()) : !!selectedGroup && !selectedGroup.problem));
  const configured=$derived(ready && allowed && validGroup && cloud.validCount && !!ami);
  async function documentation() {
    docsError="";
    try { await invoke("cloud_documentation"); }
    catch(e) { docsError=String(e); }
  }
  async function go(next:DraftStep) {
    draftStep=next;
    await tick();
    title?.focus();
  }
  async function proceed() {
    if (locked || !ready) return;
    if (step==="Connection" || step==="Subscription") {
      if (!identity || step==="Subscription") await testConnection();
      if (identity && !testError) await go(allowed ? "Generators" : "Subscription");
    } else if (step==="Generators" && configured) await go("Review");
  }
  async function launch() {
    if (locked || !configured || !identity || !ami || step!=="Review") return;
    query="";
    selectFilter("All");
    imageChanged=false;
    const request=cloud.launch(credentials,group.trim(),identity.account,ami);
    await tick();
    title?.focus();
    const updatedAmi=await request;
    if (updatedAmi && identity) {
      identity.ami=updatedAmi;
      imageChanged=true;
      await go("Review");
    }
    if (cloud.batch) { clearTest(); draftStep="Connection"; }
  }
  function finish() {
    if (!progress?.complete) return;
    cloud.batch=undefined;
    onfinish?.();
  }
  const machines=$derived(Object.values(cloud.machines));
  const cannotStopAll=$derived(locked || machines.some(m=>cloud.peer(m.instance)?.busy));
  const allIds=$derived(machines.map(m=>m.instance).join(","));
  const filters=["All","Connected","Pending","Failed"] as const;
  type Filter=typeof filters[number];
  let filter=$state<Filter>("All");
  let query=$state("");
  let expanded=$state(false);
  const search=$derived(query.trim().toLowerCase());
  const large=$derived(machines.length>8);
  const bucketsByStatus=$derived.by(()=>{
    const buckets:Record<Exclude<Filter,"All">,typeof machines>={Failed:[],Pending:[],Connected:[]};
    for (const m of machines) {
      if (m.stopping) buckets.Pending.push(m);
      else if (m.error) buckets.Failed.push(m);
      else if (cloud.peer(m.instance)) buckets.Connected.push(m);
      else if (m.waiting) buckets.Pending.push(m);
      else buckets.Failed.push(m);
    }
    return buckets;
  });
  const collapsed=$derived(large && filter==="All" && !search && !expanded);
  const visible=$derived((filter==="All"
    ? [...bucketsByStatus.Failed,...bucketsByStatus.Pending,...(collapsed?[]:bucketsByStatus.Connected)]
    : bucketsByStatus[filter]).filter(m=>!search || m.instance.toLowerCase().includes(search) || m.ip?.includes(search)));
  function selectFilter(next:Filter) {
    filter=next;
    expanded=false;
    confirm="";
  }
</script>

{#snippet fleet()}
{#if machines.length}
  <div class="fleet">
    {#if large}
      <h3>EC2 <small>{machines.length} instances in this session</small></h3>
    {:else if progress && !listOnly}
      <h3>EC2 instances in this session</h3>
    {:else}
      <h3 role="status">EC2 · {cloud.connected} of {machines.length} connected</h3>
    {/if}
    {#if confirm===allIds && machines.length>1}
      <button type="button" onclick={()=>confirm=""}>Cancel</button>
      <button type="button" class="danger" disabled={cannotStopAll} onclick={()=>{confirm="";void cloud.terminateAll()}}>Confirm termination of all {machines.length}</button>
    {:else if machines.length>1}
      <button type="button" class="danger" disabled={cannotStopAll} onclick={()=>confirm=allIds}>Terminate all{large ? " "+machines.length : ""}</button>
    {/if}
  </div>
  {#if confirm===allIds && machines.length>1}
    <small>Terminate every EC2 instance launched in this session, including offline instances and those still starting?</small>
  {/if}
  {#if large || filter!=="All" || query}
    <div class="tools">
      <div role="group" aria-label="Filter by status">
        {#each filters as name}
          <button type="button" aria-pressed={filter===name} onclick={()=>selectFilter(name)}>
            {#if name!=="All"}<i class={name}></i>{/if}
            {name} <b>{name==="All"?machines.length:bucketsByStatus[name].length}</b>
          </button>
        {/each}
      </div>
      <input type="search" aria-label="Search by IP or instance ID" placeholder="Search IP or instance ID" bind:value={query} oninput={()=>confirm=""}/>
    </div>
  {/if}
  {#key filter + ":" + search}
  <div class="instances" class:large>
  {#each visible as m (m.instance)}
    {@const peer=cloud.peer(m.instance)}
    <div class="machine">
      <div>
        <strong>{m.ip ?? (m.waiting?"Starting EC2…":"No public IP")}</strong>
        <small>{m.region} · {m.size} · {m.instance}</small>
        {#if m.error}<small role="alert">{m.error}</small>{/if}
      </div>
      <span class:online={!!peer} class:failed={!peer&&!m.waiting&&!m.stopping} role="status">{m.stopping?"Terminating…":peer?peer.busy?"Busy":"Connected":m.waiting?m.status:m.error?"Failed":"Offline"}</span>
      {#if !peer && !m.waiting && !m.stopping}
        <button type="button" disabled={locked||m.stopping} onclick={()=>cloud.connect(m.instance)}>Retry</button>
      {/if}
      {#if confirm===m.instance}
        <button type="button" onclick={()=>confirm=""}>Cancel</button>
        <button type="button" class="danger" disabled={locked||m.stopping||peer?.busy} onclick={()=>{confirm="";void cloud.terminate(m.instance)}}>Confirm termination</button>
      {:else}
        <button type="button" disabled={locked||m.stopping||peer?.busy} onclick={()=>confirm=m.instance}>Terminate</button>
      {/if}
    </div>
  {:else}
    {#if !collapsed || !bucketsByStatus.Connected.length}
      <div class="empty" role="status">No matching generators.
        <button type="button" class="ghost" onclick={()=>{query="";selectFilter("All")}}>Clear filters</button>
      </div>
    {/if}
  {/each}
  </div>
  {/key}
  {#if large && filter==="All" && !search && bucketsByStatus.Connected.length}
    <button class="disclosure" type="button" aria-expanded={expanded} onclick={()=>{expanded=!expanded;confirm=""}}>
      <span aria-hidden="true">›</span> {expanded?"Hide":"Show"} {bucketsByStatus.Connected.length} connected generators
    </button>
  {/if}
{/if}
{/snippet}
{#if listOnly || !progress}{@render fleet()}{/if}
{#if !listOnly}
  <section class="wizard" aria-label="Launch load generators">
    <header>
      <h3>Launch load generators</h3>
      <button class="ghost docs" type="button" onclick={documentation}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true">
          <path d="M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14"/>
        </svg>
        Documentation ↗
      </button>
    </header>
    {#if docsError}<p role="alert">{docsError}</p>{/if}
    <ol aria-label="Launch steps">
      {#each steps as name,i}
        <li class:active={stepIndex===i} class:done={i<stepIndex} aria-current={stepIndex===i?"step":undefined}>
          <span>{i<stepIndex?"✓":i+1}</span>{name}
        </li>
      {/each}
    </ol>
    {#if progress}
      <div class="body startup">
        <h4 tabindex="-1" bind:this={title}>{progress.complete?"Load generators ready":progress.stalled?"Check generator connections":"Starting load generators"}</h4>
        <div class="progress" role="status">
          <progress aria-label="Connected generators" value={progress.ready} max={progress.total}></progress>
          <strong>{progress.ready} of {progress.total} connected</strong>
        </div>
        <small>{cloud.pending || (progress.complete
          ? "Choose Finish to select your generators on the Run screen."
          : progress.stalled ? "Retry the affected connections or terminate the instances you no longer need."
          : "Startup can take up to three minutes. You can close this window and follow progress on Run.")}</small>
        {@render fleet()}
      </div>
      {#if cloud.error}<p role="alert">{cloud.error}</p>{/if}
      <footer>
        <button type="button" disabled={locked} onclick={()=>{cloud.batch=undefined;void go("Connection")}}>Launch more</button>
        {#if progress.complete}
          <button type="button" class="primary" onclick={finish}>Finish</button>
        {:else}
          <button type="button" onclick={()=>onfinish?.()}>Continue in background</button>
        {/if}
      </footer>
    {:else}
    <div class="body">
      <h4 tabindex="-1" bind:this={title}>{titles[draftStep]}</h4>
      <fieldset disabled={locked}>
        {#if step==="Connection"}
          <div class="row">
            <label for="ec2-profile">AWS profile</label>
            <button type="button" class="ghost" disabled={loading} onclick={refreshProfiles}>Refresh profiles</button>
          </div>
          <div class="picker">
            <span aria-hidden="true">{loading?"Loading profiles…":cloud.profile || (profiles.length?"Select an AWS profile":"No profiles available")}</span>
            <select id="ec2-profile" disabled={loading || !profiles.length} value={cloud.profile} onchange={e=>{cloud.profile=e.currentTarget.value;localStorage.setItem(profileKey,cloud.profile)}}>
              <option value="" disabled>{loading?"Loading profiles…":profiles.length?"Select an AWS profile":"No profiles available"}</option>
              {#each profiles as profile (profile)}<option value={profile}>{profile}</option>{/each}
            </select>
          </div>
          {#if profileError}
            <small role="alert">{profileError}</small>
          {:else if !loading && !profiles.length}
            <small>Open Documentation to configure a profile, then refresh this list.</small>
          {:else if ready && sso}
            <small>Session expired? {#if profileArg}Run <code>aws sso login --profile {profileArg}</code> in a terminal.{:else}Sign in with AWS SSO using your quoted profile name.{/if}</small>
          {:else if ready && sso===false && /InvalidClientTokenId|ExpiredToken|UnrecognizedClient|SignatureDoesNotMatch/i.test(testError+" "+groupError)}
            <small role="alert">AWS rejected this profile. Renew its credentials in the AWS CLI or choose a different profile.</small>
          {:else}
            <small>Studio uses your AWS CLI credentials. You can change profiles before launch.</small>
          {/if}
          <RegionMap bind:selected={cloud.region}/>
          <div class="verify">
            <button type="button" disabled={!ready || testing} onclick={testConnection}>{testing?"Testing…":"Test connection"}</button>
            {#if identity}
              <div role="status"><strong class="online">✓ Connected · {identity.account}</strong><small>{identity.arn}</small>
                <small>{status==="private"?"Private AMI · No subscription needed":status==="active"?"Marketplace subscription active":"Continue to check Marketplace access."}</small></div>
            {:else if testError}
              <span role="alert">{testError}</span>
            {:else}
              <small>Continuing also checks your account. No instances will start yet.</small>
            {/if}
          </div>
        {:else if step==="Subscription"}
          <strong>Account {identity?.account} · {cloud.profile}</strong>
          {#if status==="denied"}
            <div role="alert">Studio cannot read subscriptions. Ask your administrator for <code>aws-marketplace:SearchAgreements</code> and check again.</div>
          {:else if status==="error"}
            <div role="alert">Couldn’t verify Marketplace access. {identity?.subscription.message}</div>
          {:else if status==="pending"}
            <div role="status">Your agreement has a future start date. Check again after it takes effect.</div>
          {:else}
            <div>No active BreakTest subscription found. Sign in to AWS Marketplace with the account above and review the terms, or send the link to your administrator.</div>
            <small>Already subscribed? AWS may take a few minutes to show the agreement. Check again before subscribing.</small>
          {/if}
          <div class="cost"><div><strong>{usd(softwareRate)} per running generator-hour</strong> plus AWS infrastructure.</div>
            <small>Studio only checks access. You accept the terms in AWS Marketplace, then return here to launch.</small>
          </div>
          <div class="row">
            <button type="button" onclick={()=>listingAction(false)}>Open AWS Marketplace ↗</button>
            <button type="button" onclick={()=>listingAction(true)}>{copied?"Link copied":"Copy link for admin"}</button>
          </div>
          {#if linkError}<small role="alert">{linkError} <code>{identity?.listing}</code></small>{/if}
          {#if testError}<small role="alert">{testError}</small>{/if}
        {:else if step==="Generators"}
          <div class="row"><strong>Instance type</strong><small>ARM64 · {region.name} ({region.id})</small></div>
          <div class="types" role="group" aria-label="Instance type">
            {#each (["c8g.medium","t4g.medium"] as const) as size}
              <button type="button" aria-pressed={cloud.size===size} onclick={()=>cloud.size=size}>
                <span class="radio"></span>
                <span><strong>{size}</strong><small>{size==="c8g.medium"?"HTTP and API tests":"Browser and memory-intensive tests"}</small></span>
              </button>
            {/each}
          </div>
          <div class="row count">
            <label for="ec2-count">Number of load generators</label>
            <div class="counter">
              <button type="button" aria-label="Remove one" disabled={(cloud.count??0)<=1} onclick={()=>cloud.count=(cloud.count??1)-1}>−</button>
              <input id="ec2-count" type="number" min="1" step="1" bind:value={cloud.count} aria-invalid={!cloud.validCount}/>
              <button type="button" aria-label="Add one" onclick={()=>cloud.count=(cloud.count??0)+1}>+</button>
            </div>
          </div>
          {#if !cloud.validCount}
            <small role="alert">Enter a positive whole number.</small>
          {:else if costs}
            <div class="cost" aria-live="polite">
              <div class="row"><strong>Estimated hourly cost</strong><strong>{usd(costs.total)} USD</strong></div>
              <small>AWS infrastructure {usd(costs.infrastructure)} · BreakTest {usd(costs.software)} {status==="private"?"(private AMI)":""} · Excludes variable charges and taxes</small>
            </div>
          {/if}
          <div class="row">
            <label for="ec2-security-group">Security group</label>
            <button class="ghost" type="button" disabled={!ready||loadingGroups} onclick={()=>reload++}>Refresh groups</button>
          </div>
          {#if groupError}
            <input id="ec2-security-group" placeholder="sg-…" spellcheck="false" bind:value={group}/>
            <small role="alert">Enter a group ID or refresh. {groupError}</small>
          {:else}
            <div class="picker">
              <span aria-hidden="true">{loadingGroups?"Loading groups…":selectedGroup?selectedGroup.name+" · "+selectedGroup.id:usable.length?"Select a security group":"No compatible groups"}</span>
              <select id="ec2-security-group" disabled={!ready || loadingGroups || !groups.length}
                value={group} onchange={e=>{group=e.currentTarget.value;localStorage.setItem(groupStorageKey,group)}}>
                <option value="">{loadingGroups?"Loading groups…":ready && !usable.length?"No compatible groups":"Select a security group"}</option>
                {#each usable as g (g.id)}<option value={g.id}>{g.name} · {g.id}</option>{/each}
                {#if blocked.length}
                  <optgroup label="Incompatible TCP 7357 rules">
                    {#each blocked as g (g.id)}<option value={g.id} disabled title={g.problem ?? ""}>{g.name} · {g.id}</option>{/each}
                  </optgroup>
                {/if}
              </select>
            </div>
            <div class="row network">
              <small>Allow TCP 7357 from your public IPv4 in the default VPC.</small>
              <button type="button" disabled={!ready || loadingGroups || !groupStorageKey} onclick={createGroup}>Create for my IP</button>
            </div>
          {/if}
        {:else}
          <dl>
            <dt>Account</dt><dd>{identity?.account} · {credentials.profile}</dd>
            <dt>Region</dt><dd>{region.name} · {region.id}</dd>
            <dt>Generators</dt><dd><strong>{cloud.count} × {cloud.size}</strong> · ARM64</dd>
            <dt>Security group</dt><dd>{selectedGroup ? selectedGroup.name+" · " : ""}{group}</dd>
            <dt>{status==="private"?"Private":"Marketplace"} AMI</dt><dd><code>{ami}</code></dd>
          </dl>
          {#if imageChanged}
            <p role="alert">The AWS Marketplace image changed. No instances started. Review the updated AMI and launch again.</p>
          {/if}
        {/if}
        {#if costs && step==="Review"}
          <div class="cost" aria-live="polite">
            <div class="row"><strong>Estimated hourly cost · {cloud.count} × {cloud.size}</strong><strong>{usd(costs.total)} USD</strong></div>
            <div class="row"><small>AWS · EC2, public IPv4 and 8 GiB gp3 per instance</small><span>{usd(costs.infrastructure)}</span></div>
            <div class="row"><small>BreakTest · {status==="private"?"Private AMI":usd(softwareRate)+" per generator-hour"}</small><span>{usd(costs.software)}</span></div>
            <small>Regional On-Demand estimate with storage at $0.08/GB-month. Excludes data transfer, taxes and extra CPU credits.</small>
          </div>
          <small>Terminate instances before closing Studio. Startup schedules termination after two hours. Check EC2 if startup fails.</small>
        {/if}
      </fieldset>
      {#if setupError}<p role="alert">{setupError}</p>{/if}
      {#if cloud.pending}<p role="status">{cloud.pending}</p>{/if}
    </div>
    {#if cloud.error}<p role="alert">{cloud.error}</p>{/if}
    <footer class:inFlow={step==="Generators" || step==="Review"}>
      {#if step!=="Connection"}<button type="button" disabled={locked} onclick={()=>go(step==="Review"?"Generators":"Connection")}>Back</button>
      {:else}<small>{region.name} · {region.id}</small>{/if}
      {#if step==="Review"}
        <button type="button" class="primary" disabled={locked||!configured} onclick={launch}>{cloud.count===1?"Launch instance":`Launch ${cloud.count} instances`}</button>
      {:else if step==="Subscription"}
        <button type="button" class="primary" disabled={locked||!ready} onclick={proceed}>{testing?"Checking…":"Check again"}</button>
      {:else}
        <button type="button" class="primary" disabled={locked || (step==="Connection"?!ready:!configured)} onclick={proceed}>{step==="Connection"?"Continue":"Review launch"} →</button>
      {/if}
    </footer>
    {/if}
  </section>
{/if}
<style>
  .progress {display:flex;align-items:center;gap:14px;margin-bottom:8px;flex-wrap:wrap}
  progress {flex:1;min-width:100px;accent-color:var(--accent)}
  .startup .fleet {margin-top:16px;border-top:1px solid var(--line);padding-top:10px}
  .instances {max-height:28vh;overflow:auto;overscroll-behavior:contain}
  .large .machine {padding:5px 0}
  .large .machine strong {display:inline-block;min-width:110px;margin-right:8px}
  .large .machine strong + small {display:inline-block}
  .fleet h3 small {font-weight:400}
  .tools,.tools div,.tools button,.disclosure {display:flex;align-items:center;gap:6px;flex-wrap:wrap}
  .tools {gap:10px;padding:4px 0 10px;border-bottom:1px solid var(--line)}
  .tools button {background:transparent;border-color:transparent;padding:6px 8px;font-size:12px}
  .tools button:hover {background:var(--raised)}
  .tools button[aria-pressed=true] {background:var(--select);border-color:var(--accent);color:var(--accent)}
  .tools b {font-variant-numeric:tabular-nums}
  .tools i {width:7px;height:7px;border-radius:50%;background:var(--ok)}
  .tools .Pending {background:var(--warn)}
  .tools .Failed {background:var(--bad)}
  .tools input {flex:1;min-width:min(100%,190px);font-size:12px}
  .empty {padding:12px;color:var(--dim);text-align:center}
  .disclosure {background:none;border:none;color:var(--accent);padding:9px 2px;font-size:12px}
  .disclosure span {font-size:18px;line-height:1}
  .disclosure[aria-expanded=true] span {transform:rotate(90deg)}
  .machine div {flex:1 1 200px;min-width:0}
  .machine span {color:var(--warn);overflow-wrap:anywhere}
  .machine .failed {color:var(--bad)}
  .fleet,.machine,header,footer,.row,.verify {display:flex;align-items:center;gap:10px;flex-wrap:wrap}
  .fleet h3,.machine div {margin-right:auto}
  .machine {padding:10px 0;border-bottom:1px solid var(--line)}
  small {display:block;color:var(--dim);font-size:12px;line-height:1.55;overflow-wrap:anywhere}
  h3 {margin:8px 0;font-size:15px}
  .machine .online {color:var(--ok)}
  .danger,[role=alert] {color:var(--bad);overflow-wrap:anywhere}
  .wizard {margin-top:16px;container-type:inline-size}
  header,footer,.row {justify-content:space-between}
  .ghost {color:var(--accent);padding:4px 2px}
  .ghost:hover:not(:disabled) {border-color:transparent;text-decoration:underline}
  ol {display:flex;flex-wrap:wrap;list-style:none;padding:0;gap:12px;margin:12px 0 18px}
  li {display:flex;align-items:center;gap:8px;color:var(--dim);font-weight:550}
  li:not(:last-child) {flex:1}
  li:not(:last-child)::after {content:"";height:1px;background:var(--line);flex:1;margin-left:4px}
  li span {display:grid;place-items:center;width:24px;height:24px;border-radius:50%;background:var(--raised);font-size:12px}
  li.active,li.done {color:var(--accent)}
  .active span {background:var(--accent);color:var(--accent-text)}
  .done span,.cost {background:color-mix(in srgb,var(--accent) 9%,var(--panel))}
  .body {border:1px solid var(--line);border-radius:12px;padding:20px}
  h4 {font-size:16px;margin:0 0 16px;outline:none}
  fieldset {border:0;min-width:0;margin:0;padding:0;display:grid;grid-template-columns:minmax(0,1fr);gap:7px}
  label {font-weight:600}
  input {display:block;width:100%;height:36px;padding:6px 10px}
  /* Keep the native menu and keyboard behavior. Its closed value cannot wrap in WebKit. */
  .picker {position:relative;display:flex;align-items:center;background:var(--bg);border:1px solid var(--line);border-radius:6px;min-height:36px;padding:7px 34px 7px 10px}
  .picker span {min-width:0;overflow-wrap:anywhere}
  .picker::after {content:"";position:absolute;right:14px;top:calc(50% - 5px);height:6px;width:6px;border:solid currentColor;border-width:0 1.5px 1.5px 0;transform:rotate(45deg);pointer-events:none}
  .picker select {position:absolute;inset:0;width:100%;height:100%;opacity:0;cursor:pointer}
  .picker:has(> select:disabled) {opacity:.55}
  .picker:focus-within {outline:2px solid var(--accent);outline-offset:1px}
  .types {display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:10px}
  .types button {white-space:normal;min-height:32px}
  .verify {margin-top:9px;border-top:1px solid var(--line);padding-top:16px;min-height:54px}
  .verify>:last-child,.network small {flex:1;min-width:155px}
  .types button {padding:12px;gap:10px;text-align:left;background:var(--panel);border-radius:8px}
  .types button[aria-pressed=true] {border-color:var(--accent);background:color-mix(in srgb,var(--accent) 6%,var(--panel))}
  .radio {width:15px;height:15px;border-radius:50%;border:1px solid var(--dim);flex:none}
  [aria-pressed=true] .radio {border:4px solid var(--accent)}
  .count {padding:5px 0}
  .counter {display:flex;gap:4px}
  .counter input {width:78px;text-align:center}
  .counter button {font-size:17px;width:36px;justify-content:center}
  dl {display:grid;grid-template-columns:1fr 3fr;gap:0;margin:0}
  dt,dd {padding:8px 0;margin:0;border-top:1px solid var(--line);overflow-wrap:anywhere}
  dt {color:var(--dim)}
  .cost {display:grid;gap:4px;font-variant-numeric:tabular-nums;border-radius:8px;padding:9px 12px;line-height:1.55}
  footer {position:sticky;bottom:0;z-index:1;background:var(--panel);margin-top:6px;padding:10px 0 2px;box-shadow:0 12px 0 var(--panel)}
  footer.inFlow {position:static}
  .body :is(button,input,select) {scroll-margin-bottom:70px}
  footer button {min-height:34px;padding-inline:16px}
  code {overflow-wrap:anywhere;user-select:text}
  @container (max-width:520px) {
    .types {grid-template-columns:1fr}
    ol {display:grid;grid-template-columns:1fr 1fr;gap:6px}
    li {gap:4px;font-size:12px}
    li:not(:last-child)::after {display:none}
    .body {padding:12px}
    dl {grid-template-columns:1fr}
    dt {padding-bottom:0}
    dd {border:0;padding-top:2px}
  }
</style>
