// Equivalent of the source Groovy participation ticket logger.
try {
  const payload = response.json();
  for (const participation of payload.result ?? []) {
    for (const ticketGroup of participation.tickets ?? []) {
      for (const ticket of ticketGroup.ticketList ?? []) {
        if (ticket.numbers != null) {
          const ticketNumber = String(ticket.letters || '') + String(ticket.numbers);
          log.info('Ticket number: ' + ticketNumber);
        }
      }
    }
  }
} catch (e) {
  log.warn('Could not read ticket numbers from /api/participations response: ' + e.message);
}
