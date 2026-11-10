-- Port of the Groovy IBAN generator. Check digits by folding the digits modulo 97.
local function generateReknr()
    while true do
        local n1 = 0
        local n2 = math.random(1, 9)
        local n3 = math.random(0, 9)
        local n4 = math.random(0, 9)
        local n5 = math.random(0, 9)
        local n6 = math.random(0, 9)
        local n7 = math.random(0, 9)
        local n8 = math.random(0, 9)
        local n9 = math.random(0, 9)
        local n10 = 0

        local reknrpart1 = (n1 * 10) + (n2 * 9) + (n3 * 8) + (n4 * 7) + (n5 * 6) + (n6 * 5) + (n7 * 4) + (n8 * 3) + (n9 * 2)

        local modulo = reknrpart1 % 11
        if modulo ~= 1 then
            if modulo > 0 then
                n10 = 11 - modulo
            end
            return "" .. n1 .. n2 .. n3 .. n4 .. n5 .. n6 .. n7 .. n8 .. n9 .. n10
        end
    end
end

local bankCodes = {
    "NLOB",
    "INGB",
    "RABO",
    "ABNA",
    "ASNB",
    "BUNQ",
    "KNAB",
    "SNSB",
    "TRIO",
}
local bic = bankCodes[math.random(1, #bankCodes)]

local controlenr_prefix = ""
for i = 1, #bic do
    controlenr_prefix = controlenr_prefix .. (string.byte(bic, i) - 55)
end

local controlenr_postfix = "232100" -- NL
local rekeningnr = generateReknr()
local controlenr = controlenr_prefix .. rekeningnr .. controlenr_postfix
local rest = 0
for i = 1, #controlenr do
    rest = (rest * 10 + (string.byte(controlenr, i) - 48)) % 97
end
local controlegetal = tostring(98 - rest)
if #controlegetal < 2 then
    controlegetal = "0" .. controlegetal
end
local iban = "NL" .. controlegetal .. bic .. rekeningnr

-- Insert spaces for desired format
local formattedIban = string.sub(iban, 1, 4) .. "　" ..
                      string.sub(iban, 5, 8) .. "　" ..
                      string.sub(iban, 9, 12) .. "　" ..
                      string.sub(iban, 13)

log.info("iban = " .. formattedIban)

vars.put("iban", formattedIban)
