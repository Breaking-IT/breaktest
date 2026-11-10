-- Typical glue: parse a JSON response, pick values, build a string, set a variable.
local data = json.decode(response.body)
local items = data.items
local item = items[math.random(1, #items)]
local total = 0
for i = 1, #items do
    if items[i].stock > 0 then
        total += items[i].price
    end
end
local orderRef = "order-" .. item.id .. "-" .. string.sub(data.token, 1, 8) .. "-" .. string.format("%.2f", total)
vars.put("orderRef", orderRef)
