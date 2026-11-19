-- Generates an account-shaped fixture with a fictional prefix and issuer.
local issuers = {"FAKA", "FAKB", "FAKC", "FAKD", "FAKE", "FAKF", "FAKG", "FAKH", "FAKI"}
local issuer = issuers[math.random(1, #issuers)]

local function accountDigits()
    while true do
        local digits = "0"
        local weightedSum = 0
        for weight = 9, 2, -1 do
            local digit = math.random(weight == 9 and 1 or 0, 9)
            digits = digits .. digit
            weightedSum = weightedSum + digit * weight
        end
        local check = (11 - weightedSum % 11) % 11
        if check < 10 then
            return digits .. check
        end
    end
end

local account = accountDigits()
local digits = ""
for i = 1, #issuer do
    digits = digits .. (string.byte(issuer, i) - 55)
end
digits = digits .. account .. "353500"
local remainder = 0
for i = 1, #digits do
    remainder = (remainder * 10 + string.byte(digits, i) - 48) % 97
end
local fixture = table.concat({string.format("ZZ%02d", 98 - remainder), issuer,
    string.sub(account, 1, 4), string.sub(account, 5)}, "　")
log.info("iban = " .. fixture)
vars.put("iban", fixture)
