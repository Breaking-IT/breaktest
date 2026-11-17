// Generates a valid Dutch IBAN, formatted in groups of four (the benchmark's per-request script).
// Math.random follows JavaScript semantics and is not controlled by the plan seed.
export function generateIban(): string {
  function generateReknr() {
    while (true) {
      const n1 = 0;
      const n2 = Math.floor(Math.random() * 9) + 1;
      const n3 = Math.floor(Math.random() * 10);
      const n4 = Math.floor(Math.random() * 10);
      const n5 = Math.floor(Math.random() * 10);
      const n6 = Math.floor(Math.random() * 10);
      const n7 = Math.floor(Math.random() * 10);
      const n8 = Math.floor(Math.random() * 10);
      const n9 = Math.floor(Math.random() * 10);
      let n10 = 0;

      const reknrpart1 =
        n1 * 10 +
        n2 * 9 +
        n3 * 8 +
        n4 * 7 +
        n5 * 6 +
        n6 * 5 +
        n7 * 4 +
        n8 * 3 +
        n9 * 2;

      const modulo = reknrpart1 % 11;
      if (modulo !== 1) {
        if (modulo > 0) {
          n10 = 11 - modulo;
        }
        return "" + n1 + n2 + n3 + n4 + n5 + n6 + n7 + n8 + n9 + n10;
      }
    }
  }

  const bankCodes = [
    "NLOB",
    "INGB",
    "RABO",
    "ABNA",
    "ASNB",
    "BUNQ",
    "KNAB",
    "SNSB",
    "TRIO",
  ];
  const bic = bankCodes[Math.floor(Math.random() * bankCodes.length)];

  let controlenr_prefix = "";
  for (let i = 0; i < bic.length; i++) {
    controlenr_prefix += bic.charCodeAt(i) - 55;
  }

  const controlenr_postfix = "232100"; // NL
  const rekeningnr = generateReknr();
  const controlenr = controlenr_prefix + rekeningnr + controlenr_postfix;
  let rest = 0;
  for (let i = 0; i < controlenr.length; i++) {
    rest = (rest * 10 + (controlenr.charCodeAt(i) - 48)) % 97;
  }
  const controlegetal = String(98 - rest).padStart(2, "0");
  const iban = "NL" + controlegetal + bic + rekeningnr;

  // Insert spaces for desired format
  const formattedIban =
    iban.substring(0, 4) +
    "　" +
    iban.substring(4, 8) +
    "　" +
    iban.substring(8, 12) +
    "　" +
    iban.substring(12);

  return formattedIban;
}
