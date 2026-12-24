<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { invoke } from "@tauri-apps/api/core";
  import { applyTheme, savedTheme } from "./themes";
  import links from "./help-links.json";
  import RegionMap from "./RegionMap.svelte";
  import { adminRequest, policyText } from "./aws-policy";

  const chapters = ["Before you start", "Set up permissions", "Connect to AWS", "Configure generators", "Launch and stop", "Troubleshooting"];
  let method = $state("SSO");
  let withGroups = $state(true);
  const policy = $derived(policyText(withGroups));
  const request = $derived(adminRequest(withGroups));
  let chapter = $state(0);
  let page: HTMLElement;
  let linkError = $state("");
  let copied = $state("");
  let copyError = $state("");
  type Guide = "awsInstall" | "awsSso" | "awsProfiles";

  function closeGuide() {
    void getCurrentWindow().close().catch(e=>linkError=String(e));
  }
  function theme() { applyTheme(savedTheme()); }
  theme();

  function show(index: number) {
    chapter = index;
    copied = copyError = linkError = "";
    page.scrollTop = 0;
    page.focus();
  }

  async function copy(command:string) {
    copied = copyError = "";
    try {
      await navigator.clipboard.writeText(command);
      copied = command;
    } catch { copyError = command; }
  }

  async function openGuide(event: MouseEvent, link: Guide) {
    event.preventDefault();
    linkError = "";
    try { await invoke("open_help_link", { link }); }
    catch { linkError = "Open this address in your browser: " + links[link]; }
  }
</script>

<svelte:window onstorage={theme} onkeydown={e=>{if(e.key==="Escape") closeGuide()}}/>
{#snippet docs(link: Guide, label: string)}
  <a href={links[link]} target="_blank" rel="noopener noreferrer" onclick={e => openGuide(e, link)}>{label} ↗</a>
{/snippet}
{#snippet command(text:string)}
  <div class="command">
    <code>{text}</code>
    <button type="button" onclick={()=>copy(text)} aria-label={"Copy "+text}>{copied===text?"Copied ✓":"Copy"}</button>
  </div>
  {#if copyError===text}<small role="alert">Select the command and copy it manually.</small>{/if}
{/snippet}
{#snippet block(text:string,label:string)}
  <div class="block">
    <button type="button" onclick={()=>copy(text)}>{copied===text?"Copied ✓":label}</button>
    {#if copyError===text}<small role="alert">Open the text below, select it and copy it manually.</small>{/if}
  </div>
{/snippet}
{#snippet methods()}
  <div class="methods" role="group" aria-label="Sign-in method">
    {#each ["SSO","Access keys"] as option}
      <button aria-pressed={option===method} onclick={()=>method=option}>{option}</button>
    {/each}
  </div>
{/snippet}

<div class="guide">
  <nav aria-label="AWS documentation">
    <div class="brand">BreakTest Studio</div>
    <h2>AWS guide</h2>
    <div class="links">
      {#each chapters as name,i}
        <button aria-current={chapter===i?"page":undefined} onclick={()=>show(i)}><span>0{i+1}</span>{name}</button>
      {/each}
    </div>
  </nav>
  <main tabindex="-1" bind:this={page}>
    <article>
      <header><div class="eyebrow">AWS LOAD GENERATORS &nbsp; / &nbsp; 0{chapter+1}</div>
        <button class="ghost" onclick={closeGuide}>Close ×</button>
      </header>
      <h1>{chapters[chapter]}</h1>
      {#if chapter===0}
        <p class="lead">Run a test on ARM64 machines in your own AWS account. Studio starts the instances, connects them and tracks their status.</p>
        <aside><strong>AWS Marketplace</strong>
          Use an AWS account with access to the BreakTest Load Generator listing. Each running generator costs $1.99 per hour plus AWS infrastructure charges.</aside>
        <h3>Who does what</h3>
        <dl><dt>Your AWS administrator, once per account</dt><dd>Gives you access with the right permissions, accepts the AWS Marketplace terms and checks the network. See <b>Set up permissions</b>.</dd>
          <dt>You, on this computer</dt><dd>Install the AWS CLI and sign in. See <b>Connect to AWS</b>.</dd></dl>
        <p>If you manage the AWS account yourself, do both parts in that order.</p>
        <h3>Install the AWS CLI</h3>
        <p>{@render docs("awsInstall","Install AWS CLI v2")} on this computer, then check it in a terminal:</p>
        {@render command("aws --version")}
        <p>The output should start with <code>aws-cli/2</code>. Restart Studio after installation.</p>
        <h3>Choose an AWS region</h3>
        <p>You choose the region for each launch in <b>Run → Cloud</b>. Studio lists regions with C8g support.</p>
        <details><summary>Explore regions</summary><RegionMap/></details>
        <h3>What the AWS account needs</h3>
        <ul>
          <li>The region you want to use, enabled.</li>
          <li>A default VPC in that region, with a public subnet and a route to an internet gateway.</li>
          <li>Enough EC2 quota for the number of machines.</li>
        </ul>
        <p>Studio connects to each generator directly over an encrypted WebSocket (WSS). You don’t need an SSH client.</p>
      {:else if chapter===1}
        <p class="lead">For the AWS administrator. This gives Studio only what it needs to launch, connect to and terminate its own machines.</p>
        <aside><strong>Not the administrator?</strong>Copy this request and send it to them. It includes the policy below.{#if !withGroups} Fill in your public IP address first.{/if}
          {@render block(request,"Copy request for admin")}
          <details><summary>Show the request</summary><pre>{request}</pre></details></aside>
        <h3>1. Copy the policy</h3>
        <label class="option"><input type="checkbox" bind:checked={withGroups}/> <span>Allow <b>Create for my IP</b>
          <small>Lets Studio create a security group for the user’s own IP address. AWS can’t limit this to Studio’s groups, so it also allows adding inbound rules to, and deleting, other security groups. Without it, create a group yourself: one inbound rule, TCP 7357, from the user’s public IPv4 (/32).</small></span></label>
        {@render block(policy,"Copy policy")}
        <details><summary>Show the policy</summary><pre>{policy}</pre></details>
        <p>It allows launching only c8g.medium and t4g.medium machines named <b>BreakTest Studio</b>, and terminating only machines with that name. That includes machines a colleague launched with Studio in the same account.</p>
        <h3>2. Give it to the user</h3>
        {@render methods()}
        {#if method==="SSO"}
          <p>Recommended: users sign in through the browser and no permanent keys are stored on their computer.</p>
          <ol>
            <li>In the AWS console, open <b>IAM Identity Center → Permission sets</b> and choose <b>Create permission set</b>.</li>
            <li>Choose <b>Custom permission set</b>, open <b>Inline policy</b> and paste the policy.</li>
            <li>Name it, for example <code>BreakTestStudio</code>, and create it.</li>
            <li>Open <b>AWS accounts</b>, select the account, choose <b>Assign users or groups</b>, and pick the user and the permission set.</li>
            <li>Send the user the start URL, the SSO region, the account ID and the name of the permission set, which is the role they choose.</li>
          </ol>
        {:else}
          <p>Use this only if you don’t have IAM Identity Center. Access keys keep working until you remove them, so use a separate user and replace the keys regularly.</p>
          <ol>
            <li>In the AWS console, open <b>IAM → Policies</b>, choose <b>Create policy</b>, then <b>JSON</b>, and paste the policy.</li>
            <li>Name it, for example <code>BreakTestStudio</code>, and create it.</li>
            <li>Open <b>IAM → Users</b> and create a user without console access. Attach the policy directly.</li>
            <li>Open the user’s <b>Security credentials</b> and create an access key for the command line.</li>
            <li>Give the user the key through a password manager, not by email or chat.</li>
          </ol>
        {/if}
        <h3>3. Accept the Marketplace terms</h3>
        <p>Subscribe the same AWS account to <b>BreakTest Load Generator</b> in AWS Marketplace. The person who does this needs permission to subscribe, for example the AWS managed policy <code>AWSMarketplaceManageSubscriptions</code>. Studio users don’t need it.</p>
      {:else if chapter===2}
        <p class="lead">Sign in with the AWS CLI on this computer, then select the profile in <b>Run → Cloud</b>. If you already have a working profile with the right permissions, go straight to step 3.</p>
        {@render methods()}
        <p>The commands use <code>breaktest</code> as the profile name. Choose another name if you already use that one.</p>
        {#if method==="SSO"}
          <h3>1. Set up the profile</h3>
          <p>You need the start URL, SSO region, account and role from your administrator. The SSO region can differ from the region you launch in. AWS explains each question in its {@render docs("awsSso","SSO setup instructions")}.</p>
          {@render command("aws configure sso --profile breaktest")}
          <p>Your browser opens to approve the sign-in. Back in the terminal, choose the account and the role you were given.</p>
          <p>When the session expires, sign in again with:</p>
          {@render command("aws sso login --profile breaktest")}
        {:else}
          <h3>1. Set up the profile</h3>
          <p>Enter your access key ID and secret access key only at the prompts of this command, never in Studio. You can leave the region and output format empty.</p>
          {@render command("aws configure --profile breaktest")}
          <p>For temporary session tokens or other credential providers, follow the {@render docs("awsProfiles","AWS profile instructions")}.</p>
        {/if}
        <h3>2. Check that it works</h3>
        {@render command("aws sts get-caller-identity --profile breaktest")}
        <p>You should see the 12-digit <code>Account</code> and an <code>Arn</code> with your {method==="SSO"?"role":"user"} name. Check that the account is the right one. An error here is about signing in, not about permissions.</p>
        <h3>3. Select it in Studio</h3>
        <p>Open <b>Run → Cloud</b>, choose <b>Refresh profiles</b> and select your profile.</p>
        <h3>4. Test the connection</h3>
        <p>Use <b>Test connection</b> to confirm the account and identity. <b>Continue</b> runs the same check if needed. No instances start during this step.</p>
        <p>This checks your sign-in, the subscription and access to the image. It can’t check whether you may launch machines: a missing launch permission only shows when you launch.</p>
        <h3>5. Check Marketplace access</h3>
        <p>Marketplace launches require an active agreement in the selected account. If Studio can’t check this, the policy under <b>Set up permissions</b> is missing or incomplete.</p>
        <p>Choose <b>Open AWS Marketplace</b> and verify the account ID in your browser. Review pricing and accept the terms there, or use <b>Copy link for admin</b>. Return to Studio and choose <b>Check again</b> after activation. Launch the generators from Studio.</p>
      {:else if chapter===3}
        <p class="lead">Choose a machine type for the workload, then set the number of machines you want to run.</p>
        <h3>Instance type</h3>
        <dl><dt>c8g.medium</dt><dd>Start here for HTTP and API tests.</dd>
          <dt>t4g.medium</dt><dd>Use for browser flows or tests that need more memory.</dd></dl>
        <p>The generator count sets the number of billed EC2 instances. Your test plan controls the number of virtual users (VUs).</p>
        <h3>Security group</h3>
        <p>Choose a group in the default VPC that allows only inbound TCP 7357 from the Studio computer’s public IPv4 (/32). Studio disables incompatible groups.</p>
        <aside><strong>First launch?</strong>Choose <b>Create for my IP</b> to create and select a reusable group with one /32 rule. Studio remembers it for this connection. The group remains in AWS after termination.</aside>
        <p>If your public IP changes, update the inbound rule in EC2 and select <b>Refresh groups</b>. Choose <b>Review launch</b> when ready.</p>
      {:else if chapter===4}
        <p class="lead">Review the AWS account, region, machine count and security group. Studio selects the newest available BreakTest ARM64 image from AWS Marketplace. Check the AMI ID and the estimated hourly cost for the entire fleet. If the image changes before launch, review the updated ID and launch again.</p>
        <h3>Start the machines</h3>
        <p>Select <b>Launch</b>. AWS charges apply for instances, storage, public IPv4 addresses and network traffic. The <b>Startup</b> step shows each connection. Allow up to three minutes. Choose <b>Continue in background</b> to see pending generators on Run.</p>
        <h3>Run the test</h3>
        <p>Once connected, choose <b>Finish</b>. Under Load generators, select your <b>AWS region</b>. Deselect Local to run only on AWS. Choose <b>Start test</b> and open <b>Delivery</b> to check participating hosts.</p>
        <p>Use <b>Configure → Flow settings</b> to assign flows. Choose <b>Configure → Copy IPs</b> to copy the connected generators’ addresses.</p>
        <aside><strong>Stop test leaves EC2 running.</strong>Return to <b>Run → Cloud</b> and use <b>Terminate</b> for one machine or <b>Terminate all</b> for every machine launched this session. Confirm before quitting Studio.</aside>
        <p>Startup schedules termination after two hours. If Studio closes unexpectedly or setup fails, check EC2 in each launch region for remaining instances named <b>BreakTest Studio</b>.</p>
      {:else}
        <p class="lead">Start with the message shown in the Cloud wizard.</p>
        <h3>AWS CLI or profile missing</h3>
        <p>Check AWS CLI v2 is installed and restart Studio. Run the command below on the Studio computer, then choose <b>Refresh profiles</b>.</p>
        {@render command("aws configure list-profiles")}
        <h3>Missing SSO settings</h3>
        <p>Only profiles set up for IAM Identity Center support SSO login. For a profile that uses keys, skip SSO login. For SSO, configure the start URL and SSO region first.</p>
        <h3>Invalid or expired token</h3>
        <p>Renew the session using your credential provider or sign back in to your SSO profile. Retry <b>Test connection</b> and confirm the account ID.</p>
        <h3>Subscription still missing</h3>
        <p>Check that the AWS Marketplace account matches the account shown in Studio. If AWS rejected the payment method, resolve the billing issue in AWS and retry the subscription. A terminated agreement cannot launch generators. Once the agreement is active, choose <b>Check again</b>.</p>
        <h3>UnauthorizedOperation or AccessDenied</h3>
        <p>You are signed in, but not allowed to do this. AWS usually names the missing action after <code>not authorized to perform</code>. Send the whole message to your administrator.</p>
        <dl>
          <dt>aws-marketplace:SearchAgreements</dt><dd>Studio can’t check the subscription. Add the policy from <b>Set up permissions</b>.</dd>
          <dt>ec2:Describe…</dt><dd>Studio can’t read images, networks or machines. Add the same policy.</dd>
          <dt>ec2:RunInstances</dt><dd>The launch is not allowed. Check that the policy is unchanged, including the machine types and the name <b>BreakTest Studio</b>.</dd>
          <dt>ec2:CreateTags</dt><dd>Studio must name its machines when it launches them. Without this, the launch fails.</dd>
          <dt>ec2:CreateSecurityGroup or ec2:AuthorizeSecurityGroupIngress</dt><dd><b>Create for my IP</b> is not allowed. Add that part of the policy, or ask for a ready-made security group.</dd>
          <dt>ec2:TerminateInstances</dt><dd>You can’t stop the machines. Ask your administrator to terminate them now, because AWS keeps charging for them.</dd>
        </dl>
        <p>If the policy is correct, the message may mention an explicit deny or a service control policy. Those are rules of your organization, which only its AWS administrators can change.</p>
        <h3>AMI unavailable</h3>
        <p>Check that the subscription is active in the account shown in Studio and that the region is enabled for that account.</p>
        <h3>Generator stays offline</h3>
        <p>Check the current public IPv4, TCP 7357 rule, internet route and outbound access to port 7357. Choose <b>Retry</b>. Terminate unused machines before trying another launch.</p>
      {/if}
      {#if linkError}<p role="alert">{linkError}</p>{/if}
      <footer>
        {#if chapter>0}<button class="ghost" onclick={()=>show(chapter-1)}>← Previous</button>{/if}
        {#if chapter<chapters.length-1}<button class="primary" onclick={()=>show(chapter+1)}>{chapters[chapter+1]} →</button>{/if}
      </footer>
    </article>
  </main>
</div>

<style>
  .guide {height:100%;display:grid;grid-template-columns:224px minmax(0,1fr)}
  nav {padding:30px 14px;background:var(--raised);border-right:1px solid var(--line);overflow:auto}
  .brand,h2 {margin:0 10px}
  .brand {color:var(--dim);font-size:12px}
  h2 {margin-top:3px;font-size:19px}
  .links {display:grid;gap:4px;margin-top:24px}
  nav button {border-color:transparent;background:transparent;padding:10px;gap:9px;white-space:normal;text-align:left}
  nav span {font:12px ui-monospace,monospace;color:var(--dim)}
  [aria-current],[aria-pressed=true] {background:var(--panel);color:var(--accent);font-weight:600}
  [aria-current] span {color:inherit}
  main {overflow:auto;outline:none;background:var(--panel)}
  article {max-width:740px;margin:auto;padding:38px clamp(22px,5vw,56px);font-size:14px;line-height:1.65;overflow-wrap:anywhere}
  header {display:flex;align-items:center;justify-content:space-between;font-size:13px}
  .eyebrow {color:var(--accent);font-size:11px;letter-spacing:1.3px;font-weight:650}
  h1 {margin:6px 0 10px;font-size:28px;line-height:1.25;letter-spacing:-.6px}
  h3 {margin:24px 0 4px;font-size:17px}
  p {margin:6px 0 14px}
  .lead {font-size:15px;color:var(--dim);margin-bottom:20px}
  aside {padding:14px 18px;border-radius:8px;background:color-mix(in srgb,var(--accent) 8%,var(--panel));border-left:3px solid var(--accent);margin:18px 0}
  strong {display:block;margin-bottom:3px}
  .methods,footer,.command {display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  .methods button,footer button {font-size:13px}
  [aria-pressed=true] {border-color:var(--accent)}
  .command,details,dl {padding:12px 14px;background:var(--raised);border:1px solid var(--line);border-radius:8px;margin:12px 0}
  .command code {flex:1;min-width:145px}
  code {font:13px/1.6 ui-monospace,monospace;user-select:text}
  .block {display:flex;align-items:center;gap:8px;flex-wrap:wrap;margin:10px 0}
  .block button {font-size:13px}
  pre {margin:10px 0 0;max-height:340px;overflow:auto;font:12px/1.55 ui-monospace,monospace;white-space:pre-wrap;user-select:text}
  ul,ol {margin:6px 0 14px;padding-left:22px}
  li {margin:4px 0}
  .option {display:flex;align-items:flex-start;gap:9px;margin:10px 0}
  .option input {flex:none;width:15px;height:15px;margin:4px 0 0}
  .option small {display:block;color:var(--dim);font-size:12.5px;line-height:1.5}
  .command button {font-size:12px;background:var(--panel)}
  dt,summary {font-weight:600}
  dd {margin:0}
  dd+dt {margin-top:10px}
  summary {cursor:pointer}
  a {color:var(--accent);text-underline-offset:3px}
  footer {border-top:1px solid var(--line);padding-top:18px;margin-top:28px}
  .primary {margin-left:auto}
  [role=alert] {color:var(--bad)}
  @media(max-width:720px) {
    .guide {grid-template-columns:1fr;grid-template-rows:auto minmax(0,1fr)}
    nav {padding:8px;border:0;border-bottom:1px solid var(--line)}
    .brand,h2 {display:none}
    .links {display:flex;flex-wrap:wrap;margin:0}
    nav button {white-space:nowrap;padding:4px 7px;font-size:12px}
    article {padding-top:24px}
  }
</style>
