// Equivalent of the Jsoup Groovy postprocessor on the order success response.
const ticketNumbers = response.select('.purchased-ticket-number-list__item').map(item => {
  const letters = response.select('.ticket-letters', item.html).map(n => n.text).join(' ').replace(/\s+/g, '');
  const digits = response.select('.ticket-numbers', item.html).map(n => n.text).join(' ').replace(/\s+/g, '');
  return letters && digits ? letters + digits : null;
}).filter(Boolean);
if (ticketNumbers.length === 0) {
  log.warn('No ticket number found in the order success response');
} else {
  for (const ticketNumber of ticketNumbers) log.info('Purchased ticket number: ' + ticketNumber);
}
