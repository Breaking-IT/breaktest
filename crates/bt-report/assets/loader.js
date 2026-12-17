// Only the bundled viewer is executable. Run labels stay in the inert data element.
(async () => {
  async function unpack(id) {
    const node = document.getElementById(id);
    const binary = atob(node.textContent);
    node.textContent = "";
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < bytes.length; i++) bytes[i] = binary.charCodeAt(i);
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    return new Response(stream).text();
  }
  const [data, viewer] = await Promise.all([unpack("report-data"), unpack("report-viewer")]);
  document.getElementById("report-data").textContent = data;
  const script = document.createElement("script");
  script.textContent = viewer;
  document.body.append(script);
  script.remove();
})().catch(() => {
  document.body.textContent =
    "Could not unpack this report. Use a browser with gzip DecompressionStream support and check that the file is complete.";
});
