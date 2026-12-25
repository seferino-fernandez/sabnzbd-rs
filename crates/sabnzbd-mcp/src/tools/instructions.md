This server works with one SABnzbd instance, a Usenet downloader. Use it to list and add NZB downloads, to pause, resume, reorder, retry and delete them, and to read the queue, the history, the instance status, the warnings and the instance config.

Words. A job is one download, from the moment it is added until it is deleted: a queue job while it waits or downloads, a history job afterwards. The instance is the SABnzbd this server talks to; a server is a Usenet server the instance downloads from. To archive a history job moves it out of the normal history listing; to delete removes it for good. There are four pauses: a queue pause, a timed pause that ends by itself, a job pause for one job, and a post-processing pause.

Units. Sizes are bytes and speeds are bytes per second. SABnzbd's "M" is 1,048,576 bytes. Durations are whole seconds, except where an argument's name says minutes. Times are RFC 3339, in UTC.

Listings. The queue and history listings return 20 jobs unless asked for more, and each result carries the instance's own count. A result larger than the response budget fails the call and is never cut short; the error names the arguments that make it smaller.

Writes. A write reports that the instance accepted the call, not that it took effect. To check, read the queue or the history again.

Dangerous tools can delete jobs, their files or history, so get the user's agreement before calling one. The server also asks the user to confirm when the client supports form elicitation, unless the operator has turned confirmation off. Depending on the server's `confirm_destructive` setting, a client without form elicitation either runs them unasked or is refused with `confirmation_required`.

Not offered: instance administration. This server cannot change the instance config, restart or shut down the instance, or handle its keys.
