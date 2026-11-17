// SKETCH: examples/shop/scripts/iban.js as a normal exported function. Today it is a script
// step that writes `vars.put("iban", ...)`; in a JS flow it just returns the value.
// Pure computation, no host calls: this is the IBAN case from the script-engine benchmark
// (about 0.5 µs per call on V8).

const bankCodes = ["NLOB", "INGB", "RABO", "ABNA", "ASNB", "BUNQ", "KNAB", "SNSB", "TRIO"];
const digit = () => Math.floor(Math.random() * 10);

function accountNumber(): string {
    for (;;) {
        const n = [0, Math.floor(Math.random() * 9) + 1, ...Array.from({ length: 7 }, digit)];
        const sum = n.reduce((total, d, i) => total + d * (10 - i), 0);
        const modulo = sum % 11;
        if (modulo !== 1) return n.join("") + (modulo > 0 ? 11 - modulo : 0);
    }
}

export function iban(): string {
    const bic = bankCodes[Math.floor(Math.random() * bankCodes.length)];
    const account = accountNumber();
    const digits = [...bic].map((c) => c.charCodeAt(0) - 55).join("") + account + "232100";
    let rest = 0;
    for (const c of digits) rest = (rest * 10 + (c.charCodeAt(0) - 48)) % 97;
    const check = String(98 - rest).padStart(2, "0");
    const value = `NL${check}${bic}${account}`;
    return [value.slice(0, 4), value.slice(4, 8), value.slice(8, 12), value.slice(12)].join("　");
}
