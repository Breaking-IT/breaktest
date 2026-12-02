// `colors/safe` for the client: Playwright colours its call logs for a terminal; bt's results and
// diagnostics show them as plain text.
const plain = text => text;
const colors = new Proxy({}, { get: (_, key) => key === 'enabled' ? false : plain });
export default colors;
