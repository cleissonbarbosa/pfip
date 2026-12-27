# Página de apresentação do PFIP

Complemento à fase 1. Em 2026-12-27 o usuário aprovou a combinação das prévias 01 (Órbita) e 03 (Diálogo), com movimento ao longo da página e preparação para o GitHub Pages.

## Percurso

1. A abertura escura apresenta o patrimônio em um anel azul tridimensional. Suas partes se separam para identificar investimentos, imóveis e previdência. A ilustração não representa proporções financeiras.
2. Uma demonstração sobre azul mostra a conversa no cliente de IA com ondas que respondem à pergunta. O visitante pode explorar exemplos predefinidos com resultados da carteira fictícia. Os números aparecem por inteiro.
3. A página mostra o dashboard, explica o que roda na máquina da pessoa, o que o provedor da IA pode receber e como experimentar o PFIP. Dá acesso à instalação, à documentação e ao repositório.

O conteúdo é público e estático. Nenhum formulário coleta dados, nenhuma consulta chega ao serviço local ou a um modelo e nenhuma operação da plataforma é criada. A demonstração usa apenas material fictício da documentação. O dashboard e o aplicativo desktop mantêm o [guia visual](../../interface/design/README.md).

## Implementação e aceitação

- Montar a página em `site/` com HTML, CSS, JavaScript e recursos locais. Usar a marca, a navegação flutuante e os controles arredondados do PFIP. O material de apresentação tem títulos em escala de pôster, azul vivo na cena da conversa e animações próprias nas ilustrações.
- Animar a entrada das seções, a composição do anel, a pergunta e a revelação da resposta. Nenhum efeito bloqueia a rolagem ou é indispensável à leitura. Respeitar movimento e transparência reduzidos e oferecer alternativa estática ao desenho acelerado.
- Verificar teclado, menu compacto, exemplos, ligações, leitura sem JavaScript e larguras de 320 px até desktop. Confirmar que o conteúdo funciona na raiz e sob o prefixo do projeto.
- Preparar a publicação exclusiva da pasta estática no GitHub Pages. O visitante não precisa instalar o programa para conhecer o PFIP.

## Prévia e publicação

Na raiz do projeto, `python3 scripts/check-site.py` verifica os arquivos locais e as âncoras. Para ver a página, execute `python3 -m http.server 8000 --bind 127.0.0.1 --directory site` e abra [a prévia local](http://127.0.0.1:8000/).

O [fluxo Página pública](../../../.github/workflows/pages.yml) verifica a página nos pedidos de alteração. Na configuração do repositório, selecione **Settings → Pages → Build and deployment → Source → GitHub Actions**. A publicação ocorre ao enviar mudanças da página ou do fluxo para `main`. Para publicar de novo, use **Actions → Página pública → Run workflow** em `main`. A URL prevista é [cleissonbarbosa.github.io/pfip/](https://cleissonbarbosa.github.io/pfip/).

A [ADR 0034](../../adr/0034-pagina-publica-estatica.md) explica o isolamento do pacote. Se o endereço mudar, confira a URL canônica, a imagem de compartilhamento e o retorno da página 404. A marca vem de `web/priv/static/pfip-icon-glass.png`. A imagem do painel em `site/assets/dashboard.png` e os exemplos de proventos, carteira e liquidez correspondem à [Visão geral com dados fictícios](../../interface/design/imagens/visao-geral-escuro.png) de 08/12/2026.

[Configuração do Pages](https://docs.github.com/en/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site), [fluxo de publicação](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages), [upload-pages-artifact](https://github.com/actions/upload-pages-artifact/releases/tag/v5.0.1) e [deploy-pages](https://github.com/actions/deploy-pages/releases/tag/v5.0.1) verificados em 2026-12-27.
