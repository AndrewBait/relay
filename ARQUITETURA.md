# Relay — do aceite ao recibo

[Apresentação](README.md) · [Testes](TESTES.md)

## Escopo e contrato proposto

**MVP.** Um cliente cadastra um receptor autorizado, envia eventos e consulta as tentativas. Um worker assina entregas, repete falhas transitórias e separa entregas esgotadas. **Evolução.** Dashboard SSE, controle de cotas entre réplicas, rotação de segredos e reenvio manual auditado.

| Operação | Comportamento |
|---|---|
| `POST /v1/endpoints` | Registrar destino autorizado e emitir segredo uma única vez. |
| `POST /v1/events` | Receber `endpoint_id` e `event` com `Idempotency-Key`. Retornar 202 e identificadores após commit. |
| `GET /v1/deliveries/{id}` | Exibir estado, tentativas, próxima execução e motivo da última falha. |
| `POST /v1/deliveries/{id}/replays` | Criar outra entrega vinculada à original, mantendo o ID do evento e a trilha anterior. |
| `GET /v1/stream` | Atualizar o painel do cliente com mudanças de estado. |

## ADR R1 — Fila persistida no PostgreSQL

Gravar `events` e `deliveries` na mesma transação. Uma restrição única por cliente e chave permite devolver o resultado anterior para o mesmo corpo ou 409 para conteúdo diferente. Guardar um resumo do conteúdo validado. Relacionar `attempts` por entrega e número de tentativa. Indexar estado e próxima execução.

```text
pending → in_flight → delivered
             ├─→ retry_wait → in_flight
             └─→ dead_letter → nova entrega manual
```

O worker reserva um lote vencido com `FOR UPDATE SKIP LOCKED`, grava prazo e token de posse e confirma a transação antes do HTTP. Finaliza somente se ainda possuir o token. Recuperar reservas expiradas após queda. O prazo de posse deve exceder o timeout da requisição. Esse desenho reduz o tempo de lock e admite duplicidade após uma resposta perdida. O receptor deduplica pelo ID do evento na mesma transação do efeito local.

## ADR R2 — Política inicial de entrega

- HTTP 2xx confirma. Repetir timeout, falha transitória de rede, 408, 429 e 5xx. Tratar outros códigos como falha terminal e desativar redirecionamentos.
- Até cinco tentativas totais. Após a falha número `n`, sortear o atraso entre zero e `min(60, 2^(n−1))` segundos. Respeitar `Retry-After` válido como espera mínima. Registrar o próximo horário no banco.
- Usar limite global e limite por destino. Se o cliente superar a cota de entrada, devolver 429 antes de aceitar trabalho. Medir a idade da fila e o tempo até entrega.
- A semântica é de pelo menos uma tentativa para cada entrega persistida enquanto os workers puderem progredir. Um receptor permanentemente indisponível pode nunca confirmar.

## ADR R3 — Autenticidade e destino

Assinar com HMAC-SHA256 a sequência `timestamp.event_id.corpo_bruto` em bytes, usando timestamp Unix em segundos e IDs sem ponto. Enviar timestamp, ID e assinatura hexadecimal em cabeçalhos separados. O receptor verifica a assinatura em tempo constante, exige horário dentro de cinco minutos e deduplica o evento. Nova tentativa recebe timestamp atualizado. Guardar segredos cifrados e ocultá-los nos logs.

A demonstração aceita apenas receptores de laboratório cadastrados pelo operador. Isolar a rede de saída, limitar tamanho das mensagens e impedir acesso a destinos internos não autorizados. No painel mostrar status, demora, código e número da tentativa, sem conteúdo sensível.

## Implementação local

O processo Rust inicia dois listeners em loopback e o supervisor dos workers. O tráfego entre processos permanece no Mac. O gateway oferece interface local pelo navegador e termina o TLS. A sessão da interface fica separada da chave Bearer da API.

- As migrações são embutidas no binário e aplicadas ao iniciar. O SQLx habilita os recursos de migração e tipos somente no driver PostgreSQL.
- A assinatura usa os cabeçalhos `X-Timestamp`, `X-Event-Id`, `X-Endpoint-Id` e `X-Signature`. O receptor verifica o corpo exato recebido. O Relay serializa de novo o objeto `event` validado antes de armazenar esses bytes.
- O segredo por endpoint é derivado com HMAC de uma chave do ambiente, do ID e da versão. O banco guarda a versão. A criação ou rotação mostra a chave de assinatura uma vez. A rotação trava o endpoint e recusa com 409 se houver entrega em andamento.
- O limite inicial de entrada é de 100 submissões e reenvios somados por segundo e por cliente, com janela fixa em PostgreSQL. A fila permite oito envios simultâneos por processo e dois por endpoint. A reserva dura 12 segundos para um prazo HTTP de três segundos.
- O receptor local registra um único recibo por cliente e evento. Todos os aliases compartilham esse destino. No modo `flaky`, as duas primeiras chamadas de um evento novo recebem 503. No modo `down`, a prontidão falha e as entregas recebem 503.
- Os sinais SSE são locais ao processo. O histórico no banco é a fonte para retomar após reconexão. O modo local mantém indisponíveis destinos arbitrários, envio externo e publicação.
