# Relay — plano de verificação

[Decisões](ARQUITETURA.md)

Usar PostgreSQL descartável, dois workers, relógio controlado, fonte de aleatoriedade determinística e receptor local com respostas programadas. Limpar os dados entre cenários.

| Ensaio | Por que testar | Aprovação |
|---|---|---|
| 503, 503, 204 com reinício após a primeira tentativa | Provar que a espera sobrevive ao processo | Três tentativas persistidas, mesmo evento e estado final entregue. |
| Duas submissões simultâneas com a mesma chave | Evitar trabalho duplicado na entrada | Um evento e uma entrega. Mudar o corpo com a mesma chave retorna 409. |
| Encerrar o worker após o receptor gravar o efeito | Explicar o limite da garantia de entrega | A reserva expira, outro worker repete e o receptor registra apenas um efeito. |
| Resultado atrasado de um worker antigo | Impedir que uma reserva expirada sobrescreva sucesso | A atualização com token antigo afeta zero linhas. |
| 400, 429 e 503 permanente em destinos separados | Distinguir erros permanentes e temporários | Uma tentativa para 400, respeito a Retry-After no 429 e cinco tentativas antes da fila de falhas no 503. |
| Reenvio manual | Preservar auditoria | ID de entrega novo ligado ao anterior, evento original preservado. |
| Um byte alterado, segredo errado ou mensagem vencida | Verificar autenticidade | Receptor rejeita todos e aceita o vetor íntegro. |
| Cliente B consulta ou reenvia entrega de A | Isolar clientes | Nenhum dado exposto ou nova tentativa criada. |
| Destino lento em paralelo com receptor saudável | Medir contenção | Limites simultâneos respeitados, receptor saudável progride e fila esvazia ao retirar a carga. |

**Evidência para entrevista.** Mostrar a linha do tempo com tentativas e reinício, o recibo único e o gráfico de idade da fila. Medir separadamente tempo até HTTP 202 e tempo até confirmação externa. Uma API de entrada rápida pode esconder uma fila crescente.

## Cobertura executável

| Arquivo | Casos |
|---|---|
| `src/signature.rs` | Assinatura correta, segredo divergente, mutação de corpo e expiração. |
| `src/worker.rs` | Classificação por código, falha de rede, limite de tentativas, jitter e atraso mínimo de Retry-After. |
| `tests/system.rs` | API real em loopback, login Bearer, destinos, rotação, cotas, isolamento, deduplicação concorrente, reinício de worker e replay. |
| `tests/system.rs` | Bloqueio do recibo até expirar a reserva, recuperação por outro worker e confirmação tardia descartada. Queda até a fila de falhas e recuperação manual. |
| Cenário integrado opcional | Relay indisponível para receber do Ledger, retomada da outbox, recibo único e reconciliação. |

O cenário de fila de falhas adianta somente a agenda das linhas isoladas de teste. O ensaio 503 → 503 → 204 usa os atrasos reais. O teste de reserva expirada bloqueia a tabela de recibos do seu schema temporário. A API roda em portas efêmeras, sem acessar destinos externos. O roteiro de referência está no [README](README.md).

O teste de pressão entre destinos segura duas respostas com um semáforo, verifica que o terceiro envio espera e comprova o progresso do outro cliente. Um receptor de teste também responde 400 e 429 com `Retry-After` de 60 segundos. A suíte verifica o horário persistido sem aguardar um minuto.

Para repetir as medições locais com k6, siga o [relatório de desempenho](BENCHMARK.md).
