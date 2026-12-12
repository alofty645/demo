# Scheduled pg_dump backups. Same major version as the db service so dumps restore cleanly.
FROM postgres:16-alpine

COPY backup.sh /usr/local/bin/backup.sh
RUN chmod 0755 /usr/local/bin/backup.sh \
    && mkdir -p /backups \
    && chown postgres:postgres /backups

# The image's built-in unprivileged postgres user (uid 70)
USER postgres
VOLUME ["/backups"]

ENTRYPOINT ["/usr/local/bin/backup.sh"]
CMD ["schedule"]
