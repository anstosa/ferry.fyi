# build the native isolation launcher for the task architecture
FROM gcc:14-bookworm@sha256:5e927c284bf55a7dc796262e311a0703344f62f41f5621eb56843111b1d37e15 AS builder
WORKDIR /src
COPY confine.c .
RUN gcc -std=c17 -Wall -Wextra -Werror -O2 -fstack-protector-strong -D_FORTIFY_SOURCE=2 \
    -Wl,-z,relro,-z,now -o /confine confine.c

FROM python:3.13-slim-bookworm@sha256:e7eb637a371cde6969075753238611dfda78dc9eeea4b5790708ebf4f1addee7
WORKDIR /app
COPY pdf-requirements.txt render-requirements.txt ./
RUN python -m venv /app/venv \
    && /app/venv/bin/pip install --disable-pip-version-check --no-cache-dir --only-binary=:all: \
       --require-hashes -r pdf-requirements.txt -r render-requirements.txt
COPY --from=builder /confine ./confine
COPY --chmod=0444 render_contract.py render_pdf.py pdf_service.py ./
USER 65532:65532
EXPOSE 8080
CMD ["/app/venv/bin/python", "-I", "-B", "/app/pdf_service.py"]
