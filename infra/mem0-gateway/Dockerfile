# Charlie's self-hosted model-free memory gateway.
# Built independently from the former staging image.
FROM python:3.13-slim
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 PYTHONPATH=/app
RUN python -m pip install --no-cache-dir 'psycopg[binary,pool]>=3.2,<4' \
    && useradd --system --uid 10001 --no-create-home mem0
WORKDIR /app
COPY gateway.py gateway_crud.py gateway_documents.py gateway_private_facts.py gateway_private_facts_main.py ./
USER 10001:10001
EXPOSE 18744
CMD ["python", "/app/gateway_private_facts_main.py"]
