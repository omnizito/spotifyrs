# Reprodução local com Soloist

O SpotifyRS pode iniciar e controlar o Soloist a partir da página **Ligações**. A fila local e a reprodução por link usam a ligação ao Soloist. A pesquisa por nome usa uma autorização separada do catálogo Spotify.

1. Gera a tua chave Soloist no [painel oficial](https://developer.spotify.com/dashboard/soloist). Não a coloques no chat.
2. Consulta os [downloads oficiais do Soloist](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates) e extrai a versão compatível com o teu sistema numa pasta fora do repositório. No Windows, o ficheiro chama-se `soloist.exe`. No Linux, o SpotifyRS procura um ficheiro executável chamado `soloist` junto à aplicação, no `PATH` ou em `~/soloist_release_x86_64/`. Também podes indicar o seu caminho absoluto.
3. Abre o SpotifyRS e vai a **Ligações → Soloist**. Confirma o caminho do executável, introduz a chave no campo **Chave Soloist** e escolhe **Iniciar e ligar Soloist**. Se já tens o Soloist a correr, escolhe **Ligar Soloist local** com o endereço correspondente.
4. Se for a primeira vez, abre o Spotify no telemóvel na mesma rede e escolhe **SpotifyRS local** nos dispositivos disponíveis. O SpotifyRS deteta a ligação assim que o Soloist fica emparelhado.
5. Para reutilizar a chave, marca **Guardar chave neste PC** ao iniciar o Soloist pela app. Nas próximas vezes, podes deixar o campo vazio. **Esquecer chave** remove a entrada do Gestor de Credenciais do Windows ou do cofre Secret Service no Linux.

O SpotifyRS guarda o caminho do executável e o endereço local ao fechar. Marca **Iniciar e ativar Soloist ao abrir** para o SpotifyRS ligar o Soloist e ativar a reprodução neste computador assim que estiver emparelhado e inativo. A ativação automática é feita uma vez por arranque. A chave só é guardada quando selecionas **Guardar chave neste PC** e carregas em **Iniciar e ligar Soloist**. O Soloist recebe a chave como argumento de arranque, acessível a processos com permissões suficientes.

## Se «SpotifyRS local» não aparecer no Spotify

- **Mesma rede.** Abre o Spotify num telemóvel ou computador ligado à mesma rede Wi-Fi ou LAN. Redes de convidados e dados móveis não funcionam, e alguns routers isolam os dispositivos entre si.
- **Firewall.** No primeiro arranque, o Windows pode perguntar se permites o Soloist. Permite-o em redes privadas e define a rede Wi-Fi como **Privada** nas definições do Windows. No Linux, permite mDNS (UDP 5353) e o Soloist na firewall.
- **Outro Soloist já a correr.** Se o endereço já estiver em uso por outro Soloist, o SpotifyRS liga-se a ele e avisa. Essa instância mantém o nome com que foi iniciada. Fecha-a ou muda o endereço em **Ligações**.
- **Registo do Soloist.** O SpotifyRS guarda a saída do Soloist em `soloist.log`, em `%LOCALAPPDATA%\SpotifyRS` no Windows ou `~/.config/spotifyrs` no Linux. Se o Soloist não arrancar, a barra de estado mostra a última mensagem.

## Escolher o que ouvir

- **Início.** Cola um link direto de faixa do Spotify ou um URI `spotify:track:…` e escolhe **Ouvir link**. O SpotifyRS abre a faixa no Soloist.
- **A seguir.** Vê até dez faixas vindouras e carrega no botão ▶ da faixa que queres ouvir. **Atualizar fila** volta a consultar o Soloist.
- **Pesquisa.** Regista `http://127.0.0.1:8888/callback` na tua aplicação no Spotify for Developers. Em **Ligações → Biblioteca e Spotify Connect**, cola o **Client ID** e escolhe **Autorizar catálogo**. Conclui a autorização no navegador e volta a **Início**. Podes pesquisar pelo título ou artista e ouvir uma faixa a partir dos resultados. A autorização do catálogo não pede acesso a controlos de reprodução.

Usa **Ativar reprodução neste computador** em **Ligações** se o Soloist estiver emparelhado mas inativo. A barra inferior tem os controlos de reprodução. **Desligar** ou fechar a app termina o Soloist que o SpotifyRS iniciou. Se o iniciaste noutra aplicação, podes usar **Ligar Soloist local** com o endereço correspondente.

O executável Soloist não está incluído no pacote. Cada utilizador precisa da sua chave e de obter as versões oficiais; as builds expiram após 90 dias. Não expor a porta à rede: a API local não tem autenticação. O companion rejeita endereços que não sejam loopback.

## Estado da validação

Os testes usam servidores simulados para verificar a pesquisa e o envio da faixa escolhida. A reprodução real e o consumo conjunto SpotifyRS + Soloist ainda dependem da instalação e chave do utilizador. Os números de RAM em VALIDACAO.md pertencem a uma versão anterior, sem Soloist.

Referências: [integração oficial](https://developer.spotify.com/documentation/soloist/howtos/basic-integration) e [protocolo WebSocket](https://developer.spotify.com/documentation/soloist/reference/websocket-api).
