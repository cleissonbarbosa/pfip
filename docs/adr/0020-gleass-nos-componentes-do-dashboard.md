# ADR 0020 · Gleass nos componentes compartilhados do dashboard

- **Situação** Aceita
- **Data** 2026-12-11

## Contexto

O dashboard usa Gleam e Lustre e mantém seus próprios controles. O Gleass oferece controles reutilizáveis e um estilo de vidro para essa combinação de ferramentas.

## Decisão

Adotar o Gleass como biblioteca de componentes compartilhados e usar seu estilo nas peças migradas. Essa decisão atualiza a aplicação das superfícies de vidro e do movimento nesses controles, conforme a [ADR 0015](0015-direcao-visual-do-dashboard.md). Conteúdo financeiro, tipografia, estrutura e estados semânticos seguem o guia do dashboard.

O modelo Lustre conserva o estado e as ações, inclusive a decisão de deixar o vidro opaco. As telas usam o Gleass pelo módulo `ui/controls`, só pela API pública da biblioteca. A versão fixada fica na [especificação do complemento](../roadmap/especificacoes/fase-1-gleass.md) e nas instruções para agentes. A alternativa local continua disponível quando a biblioteca não atende aos requisitos de comportamento, acessibilidade ou apresentação. Os arquivos da biblioteca são empacotados junto dos demais arquivos do frontend.

## Consequências

O build do frontend resolve dependências Gleam e npm fixadas. A revisão da interface cobre o comportamento dos controles com teclado, o contraste nos dois temas e as preferências de transparência e movimento.

## Quando rever

Rever a adoção se uma atualização incompatível comprometer a acessibilidade, o empacotamento local ou os fluxos descritos no guia.
