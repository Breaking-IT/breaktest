// Generates an account-shaped fixture with a fictional prefix and issuer.
const issuers = ["FAKA", "FAKB", "FAKC", "FAKD", "FAKE", "FAKF", "FAKG", "FAKH", "FAKI"];

function accountDigits() {
  for (;;) {
    let digits = "0";
    let weightedSum = 0;
    for (let weight = 9; weight >= 2; weight--) {
      const digit = weight === 9 ? 1 + Math.floor(Math.random() * 9) : Math.floor(Math.random() * 10);
      digits += digit;
      weightedSum += digit * weight;
    }
    const check = (11 - weightedSum % 11) % 11;
    if (check < 10) return digits + check;
  }
}

function generateIban() {
  const issuer = issuers[Math.floor(Math.random() * issuers.length)];
  const account = accountDigits();
  // Decimal encodings of the issuer letters, followed by the account and ZZ00.
  let digits = "";
  for (const letter of issuer) digits += letter.charCodeAt(0) - 55;
  digits += account + "353500";
  let remainder = 0;
  for (const digit of digits) remainder = (remainder * 10 + Number(digit)) % 97;
  const check = String(98 - remainder).padStart(2, "0");
  return [`ZZ${check}`, issuer, account.slice(0, 4), account.slice(4)].join("　");
}

const fixture = generateIban();
log.info("iban = " + fixture);
vars.put("iban", fixture);
