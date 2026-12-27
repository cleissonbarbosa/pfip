# ADR 0034 · Página pública estática separada do dashboard

**Situação** — Aceita em 2026-12-27.

## Contexto

O usuário pediu uma apresentação do PFIP no GitHub Pages, com uma demonstração animada. A [ADR 0010](0010-local-primeiro.md) mantém o uso da plataforma e a guarda dos dados na máquina da pessoa.

## Decisão

Publicar somente `site/`. Esse diretório contém uma página de apresentação independente, com recursos locais, uma captura da carteira fictícia e respostas de exemplo em texto. A página não acessa o serviço do PFIP, não recebe credenciais e não conversa com provedores de IA.

## Alternativas e consequências

Servir o dashboard compilado exigiria o serviço local autenticado. Publicar a raiz ou toda a documentação incluiria arquivos alheios à apresentação. Com o pacote separado, a demonstração funciona sem servidor de aplicação e o dashboard mantém seu próprio processo de compilação. Ao atualizar a carteira de demonstração, conferir também os exemplos da [página pública](../roadmap/especificacoes/fase-1-pagina-publica.md).

Rever se o público precisar usar uma instância funcional do PFIP na web.
