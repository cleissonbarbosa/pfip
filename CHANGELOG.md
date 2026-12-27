# Mudanças

O que muda para quem usa o PFIP, versão a versão. O número segue o [versionamento semântico](https://semver.org/lang/pt-BR/). Antes da 1.0, uma versão menor pode mudar comandos e ferramentas, e a mudança é descrita aqui.

## 0.1.0 (2026-12-27)

Primeira versão pública do PFIP. Baixe o pacote do seu sistema na seção **Assets** e siga o [guia de instalação](https://github.com/cleissonbarbosa/pfip/blob/v0.1.0/README.md#instalar). O dashboard já vem no programa.

Para [explorar uma carteira fictícia](https://github.com/cleissonbarbosa/pfip/blob/v0.1.0/README.md#experimentar-com-dados-fictícios), você pode começar sem cadastrar dados pessoais ou conectar uma IA.

### Downloads

- **Linux** com glibc 2.35 ou mais recente. Escolha `pfip-linux-x86_64.tar.gz` para Intel ou AMD, ou `pfip-linux-arm64.tar.gz` para ARM de 64 bits.
- **macOS** 11 ou mais recente. Escolha `pfip-macos-arm64.tar.gz` para Apple Silicon ou `pfip-macos-x86_64.tar.gz` para Intel.
- **Windows** 10 ou mais recente para Intel ou AMD de 64 bits. Baixe `pfip-windows-x86_64.zip`.

Os arquivos **Source code** contêm o código-fonte. Para verificar os programas, consulte [os atestados de origem e o arquivo SHA256SUMS](https://github.com/cleissonbarbosa/pfip/blob/v0.1.0/docs/arquitetura/distribuicao.md#conferir-a-origem). Os programas não têm assinatura da Apple nem da Microsoft.

### Novidades

- Patrimônio consolidado de contas em corretoras, bancos, exchanges, carteiras próprias, previdência, FGTS, imóveis e veículos, com posições calculadas a partir dos lançamentos.
- Servidor MCP local, para operar tudo pelo cliente de IA que a pessoa escolher, e dashboard no navegador.
- Importação de extratos com conferência antes de confirmar, política de alocação, simulação de aporte e de rebalanceamento, rentabilidade, risco, metas, projeções e apuração de imposto.
- Conexões só de leitura com carteiras de criptoativos, com a Coinbase e, pelo Meu Pluggy, com o Open Finance.
- Banco criptografado, com backup diário e pontos de restauração.
- Programas prontos para Linux, macOS e Windows.

### Antes de usar seus dados

O projeto está em avaliação. Guarde os extratos originais e confira os resultados, principalmente os de imposto. Ao executar `pfip init`, guarde a chave fora da máquina. Sem ela, o banco e os backups não abrem.

### Para quem já usava uma versão de desenvolvimento

- O serviço passou a ser reconhecido pelo próprio diretório de dados, e não mais por quem responde na porta. Reinicie o `pfip serve` depois de atualizar.
- As fases 10 e 11, de criptoativos, saíram. Ver [De uma versão com as fases 10 e 11](https://github.com/cleissonbarbosa/pfip/blob/v0.1.0/docs/arquitetura/operacao.md#de-uma-versão-com-as-fases-10-e-11).
