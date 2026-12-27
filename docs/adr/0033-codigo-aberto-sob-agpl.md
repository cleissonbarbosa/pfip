# ADR 0033: Código aberto sob a AGPL-3.0-or-later

- **Situação:** Aceita
- **Data:** 2026-12-26

## Contexto

O PFIP nasceu num repositório privado, para uso pessoal. O autor decidiu abrir o código para que outras pessoas possam instalar e usar a plataforma na própria máquina.

Duas dependências limitam a escolha da licença:

- o FerrousDB, embutido no binário, é AGPL-3.0-or-later;
- o Gleass, compilado no dashboard, é GPL-3.0-only.

As demais têm licenças permissivas ou de alcance por arquivo, compatíveis com as duas ([THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md)).

A documentação também precisava mudar. Ela descrevia as instituições e os tipos de ativo do autor como exemplo, o que é dado pessoal mesmo sem nenhum valor.

## Decisão

1. **Licença.** O código e a documentação são distribuídos sob a [AGPL-3.0-or-later](../../LICENSE). O autor mantém os direitos sobre o que escreveu.
2. **Avisos de terceiros.** `THIRD-PARTY-NOTICES.md` lista cada componente incluído no binário, com a licença e o texto dela. É gerado por `make third-party-notices`, e `make check` falha quando ele está desatualizado.
3. **Dados pessoais.** Em quais instituições alguém tem conta, que tipos de ativo possui e quais serviços conectou são dados pessoais e não entram no repositório ([seguranca.md](../arquitetura/seguranca.md#o-repositório)). Os documentos descrevem tipos de conta.
4. **O escopo não muda.** A plataforma continua local e para uma pessoa por instalação ([ADR 0010](0010-local-primeiro.md)). Abrir o código não a torna um produto nem cria compromisso de suporte.

## Alternativas consideradas

| Alternativa | Consequência |
|---|---|
| MIT ou Apache-2.0 | O código do PFIP seria permissivo, mas o binário continuaria sob a AGPL, por causa do FerrousDB. Permitiria também uma versão fechada oferecida como serviço, com outro banco |
| GPL-3.0 | Não alcança quem oferece uma versão modificada pela rede sem distribuí-la. O binário seguiria a AGPL de qualquer forma |
| Continuar privado | Ninguém mais usa a plataforma |

## Consequências

- **O binário segue a versão 3 da AGPL.** A seção 13 da GPLv3 permite combinar o Gleass com código sob a AGPLv3. Enquanto o Gleass for GPL-3.0-only, o conjunto não pode passar a uma versão posterior.
- **Quem oferecer uma versão modificada pela rede** precisa oferecer o código dela a quem a usa. O uso local, por uma pessoa, não cria essa obrigação.
- **Uma dependência nova** precisa de licença compatível com a AGPLv3.
- **Uma contribuição externa** fica sob a AGPL, com os direitos de quem a escreveu. A partir dela, o autor não pode mais mudar a licença do conjunto sozinho.
- **Dados reais** exigem mais cuidado: um registro publicado não volta a ser privado.

A decisão sobre o histórico (Q-90) está em [Histórico público](../arquitetura/distribuicao.md#histórico-público). A política de contribuições externas (Q-91) segue em [questoes-em-aberto.md](../roadmap/questoes-em-aberto.md#publicação).

## Quando rever

- Se o FerrousDB ou o Gleass mudarem de licença.
- Se a plataforma virar produto ([futuro-produto.md](../roadmap/futuro-produto.md)).
