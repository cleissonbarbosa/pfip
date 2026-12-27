# Mudanças

O que muda para quem usa o PFIP, versão a versão. O número segue o [versionamento semântico](https://semver.org/lang/pt-BR/). Antes da 1.0, uma versão menor pode mudar comandos e ferramentas, e a mudança é descrita aqui.

## Não publicado

Primeira versão aberta ao público.

### Novidades

- Patrimônio consolidado de contas em corretoras, bancos, exchanges, carteiras próprias, previdência, FGTS, imóveis e veículos, com posições calculadas a partir dos lançamentos.
- Servidor MCP local, para operar tudo pelo cliente de IA que a pessoa escolher, e dashboard no navegador.
- Importação de extratos com conferência antes de confirmar, política de alocação, simulação de aporte e de rebalanceamento, rentabilidade, risco, metas, projeções e apuração de imposto.
- Conexões só de leitura com carteiras de criptoativos, com a Coinbase e, pelo Meu Pluggy, com o Open Finance.
- Banco criptografado, com backup diário e pontos de restauração.
- Programas prontos para Linux, macOS e Windows.

### Para quem já usava uma versão de desenvolvimento

- O serviço passou a ser reconhecido pelo próprio diretório de dados, e não mais por quem responde na porta. Reinicie o `pfip serve` depois de atualizar.
- As fases 10 e 11, de criptoativos, saíram. Ver [De uma versão com as fases 10 e 11](https://github.com/cleissonbarbosa/pfip/blob/main/docs/arquitetura/operacao.md#de-uma-versão-com-as-fases-10-e-11).
