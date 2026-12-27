# Segurança

## Relatar uma falha

**Não abra uma issue pública.** Use o [aviso privado do GitHub](https://github.com/cleissonbarbosa/pfip/security/advisories/new), também em *Security*, *Report a vulnerability*.

Diga a versão (`pfip --version`), o sistema, como reproduzir e o que alguém conseguiria com a falha. Use dados fictícios: nunca envie o seu banco, um backup, a chave, um token ou um extrato.

O projeto é mantido por uma pessoa, sem prazo garantido de resposta. A correção sai numa versão nova, e o aviso é publicado depois dela.

## Versões atendidas

O suporte cobre apenas a versão mais recente publicada em [Releases](https://github.com/cleissonbarbosa/pfip/releases). Se estiver usando o código antes da primeira publicação, inclua no relato o identificador do commit, se disponível. O programa não procura atualizações.

## O que interessa

- Ler o banco, um backup ou um segredo sem a chave.
- Usar o serviço local sem token ou sessão, inclusive a partir de uma página aberta no navegador.
- Passar do que o perfil de um token permite.
- Fazer um documento importado ou um texto de fora executar uma escrita sem a confirmação prevista.
- Dado financeiro, chave ou token em registro de execução.

As proteções e os riscos já aceitos, como um programa malicioso rodando com o seu usuário, estão em [docs/arquitetura/seguranca.md](docs/arquitetura/seguranca.md). Falha no banco de dados vai para o [FerrousDB](https://github.com/cleissonbarbosa/FerrousDB/security/advisories/new).

## Conferir um programa baixado

Ver [Conferir a origem](docs/arquitetura/distribuicao.md#conferir-a-origem).
