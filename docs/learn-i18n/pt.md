@@ 1 0
# 1. Seu primeiro programa

Este curso começa do zero e termina em threads, um banco de dados, um servidor web e chamadas diretas ao Windows.
A suíte de testes executa cada programa completo, e a saída mostrada abaixo é a que ele imprimiu.

Você precisa de Windows 10 ou mais recente, 64 bits, e de um editor de texto. Nenhuma outra ferramenta.

## O que é um programa

Um programa é um arquivo de texto com instruções. O **compilador**, `mink`, lê o arquivo e o transforma em um
`.exe` que o Windows executa sozinho.

## Instalar

Baixe o instalador na página de download e execute-o ou, se você tem Node.js:
@@ 1 1
Abra um terminal novo e confira:
@@ 1 2
## Olá

Salve isto como `hello.mink`:
@@ 1 4
Execute:
@@ 1 5
Ou compile um programa que você pode entregar a outra pessoa:
@@ 1 6
O que cada parte significa:

- `fn main()` é uma **função** chamada `main`. Todo programa começa ali.
- `{ }` guarda as instruções da função.
- `rt_print_str("...")` imprime um texto em uma linha própria. Os nomes `rt_` já fazem parte da linguagem.
- Cada instrução termina com `;`.
- `//` começa um comentário, uma nota para pessoas que o compilador ignora.

## Quando algo está errado

O compilador explica os erros com um código. Este programa usa um nome que não existe:
@@ 1 8
Leia o que um código significa com:
@@ 1 9
A seguir: [valores, decisões e laços](02-basics.md).
@@ 2 0
# 2. Valores, decisões, laços e funções

## Valores e nomes

`let` dá um nome a um valor. Um nome não muda, a menos que você escreva `mut` (mutável).
@@ 2 2
Os tipos básicos:

| Tipo | Guarda | Exemplo | Imprime com |
| --- | --- | --- | --- |
| `Int` | números inteiros de 64 bits | `42` | `rt_print_int` |
| `Bool` | sim ou não | `true` | `rt_str_from_bool`, depois `rt_print_str` |
| `Float` | números com casas decimais | `2.5` | `rt_print_float` |
| `Str` | texto | `"mink"` | `rt_print_str` |

O compilador descobre o tipo. Você também pode escrevê-lo: `let n: Int = 3;`.

## Contas e comparações
@@ 2 4
`/` entre inteiros descarta o resto, e `%` dá o resto.

## Decisões
@@ 2 6
`if` também pode produzir um valor: `let sign = if n < 0 { -1 } else { 1 };`

## Laços

`for` percorre um intervalo. `0..3` para antes do 3; `0..=3` inclui o 3. `while` repete enquanto algo for verdadeiro.
`loop` repete até `break`. `continue` pula para a próxima volta.
@@ 2 8
## Funções

Uma função recebe valores e pode devolver um. Escreva os tipos dos parâmetros e do resultado com `->`.
@@ 2 10
Funções podem chamar a si mesmas (recursão):
@@ 2 12
## O código de saída

`main` pode devolver um número. `0` significa sucesso; outros programas e scripts podem lê-lo.
@@ 2 14
Experimente: imprima os números de 1 a 30, mas imprima `-1` no lugar dos múltiplos de 3.

A seguir: [texto e memória](03-memory.md).
@@ 3 0
# 3. Texto e memória

Este capítulo trata da única regra que surpreende: **você libera o que aloca**. O MINK não tem coletor de lixo.
Em troca, os programas ficam pequenos e previsíveis, e o compilador e a execução avisam quando você erra.

## Dois tipos de texto

Um literal como `"hello"` faz parte do programa. O texto *criado durante a execução* (unido, convertido, lido de um
arquivo) ocupa memória e pertence a quem o segura.
@@ 3 2
Números viram texto com `rt_str_from_int`, `rt_str_from_float` e `rt_str_from_bool`:
@@ 3 4
Repare na ordem: `n` é usado e depois liberado. Nunca passe uma string recém-criada direto para outra chamada, porque
então nada tem um nome para liberá-la.

## Esquecer de liberar

Este programa vaza. Ele roda e depois para com o erro E-R06 e código de saída 106:
@@ 3 6
## Posse: um dono por vez

Passar um texto para a sua própria função o **move** para lá. Usá-lo depois é um erro de compilação:
@@ 3 8
Para uma função olhar sem tomar posse, empreste com `&` e leia com `*`:
@@ 3 10
Funções embutidas que só leem (`rt_print_str`, `rt_str_len`, `rt_str_byte`, `rt_str_eq`) pegam emprestado, então você
pode continuar usando o texto. Uma função que devolve texto entrega a posse a quem chamou.

## Limpeza que não dá para esquecer: defer

`defer { ... }` roda quando o bloco termina, de qualquer forma que termine:
@@ 3 12
Para o `defer` liberar algo que é seu, entregue com `defer move`:
@@ 3 14
## Olhando dentro do texto
@@ 3 16
A seguir: [seus próprios tipos](04-data.md).
@@ 4 0
# 4. Seus próprios tipos

## Vetores fixos (arrays)

Um número fixo de valores de um mesmo tipo. Ler fora do array para o programa em vez de ler lixo.
@@ 4 2
## Structs: valores que andam juntos
@@ 4 4
## Tuplas

Alguns valores sem dar nome a um tipo:
@@ 4 6
## Enums: uma entre várias formas

Uma variante pode carregar dados. `match` escolhe o caso, e o compilador confere se você cobriu todos.
@@ 4 8
## match com números

Os padrões podem ser listas ou intervalos e ter uma condição. `_` significa qualquer outra coisa.
@@ 4 10
## Genéricos: uma função, vários tipos
@@ 4 12
## Closures: pequenas funções na hora
@@ 4 14
A seguir: [coleções e módulos](05-collections-modules.md).
@@ 5 0
# 5. Coleções e módulos

## Vec: uma lista que cresce

Uma coleção é um identificador que você precisa liberar. Operações que podem movê-la devolvem o identificador,
portanto sempre atribua o resultado.
@@ 5 2
## Map: buscar por chave
@@ 5 4
## Set: cada valor uma vez
@@ 5 6
## Dividir um programa em arquivos

`mod name;` carrega `name.mink` da mesma pasta. `pub` marca o que um módulo mostra aos outros.

`shapes.mink`:
@@ 5 7
`main.mink`, ao lado:
@@ 5 9
Todos os módulos dividem um único espaço de nomes, então dois módulos não podem definir uma função com o mesmo nome. A
partir da versão seguinte à 1.0.5, um item sem `pub` em um módulo assim não pode ser nomeado como `shapes::item`.

## A biblioteca padrão

O mesmo `mod` carrega os módulos que vêm com o MINK:

| Módulo | Para |
| --- | --- |
| `strings` | buscar, cortar, aparar, substituir |
| `math` | potências, raízes, limites, máximo divisor comum |
| `collections` | mais ajudas para listas, mapas e conjuntos |
| `filesystem` | arquivos, pastas, caminhos |
| `json`, `csv`, `encoding` | formatos comuns |
| `time`, `random` | relógios e números aleatórios |
| `process`, `environment` | outros programas e configurações |
| `threads`, `tasks` | fazer várias coisas ao mesmo tempo |
| `network`, `http`, `httpserver`, `tls` | a rede |
| `sqlite` | um banco de dados pequeno |
| `hashing`, `crypto`, `zlib`, `zip` | hashes e compressão |

Todas as funções estão na referência da biblioteca padrão.

A seguir: [trabalhar com a biblioteca padrão](06-standard-library.md).
@@ 6 0
# 6. O trabalho do dia a dia

Muitas funções da biblioteca **ficam com** o texto que você passa. Se for precisar dele de novo, dê uma cópia com
`rt_str_concat(text, "")`.

## Texto
@@ 6 2
## Matemática
@@ 6 4
## Arquivos

Escrever, ler e depois apagar. O texto lido é seu para liberar.
@@ 6 6
## JSON

O documento interpretado fica em um bloco de memória que você fornece, chamado arena.
@@ 6 8
## Argumentos da linha de comando
@@ 6 10
Experimente `mink build` e depois `.\main.exe --verbose --out data.txt`. `mod cli` chega na versão seguinte à 1.0.5.

## Números aleatórios e verificações

Uma semente torna os números aleatórios repetíveis. `assert` para o programa quando algo não é verdade.
@@ 6 12
## Executar outro programa
@@ 6 14
A seguir: [MINK avançado](07-advanced.md).
@@ 7 0
# 7. MINK avançado

## Threads

Uma thread executa uma função ao lado do resto do programa. Ela recebe o endereço de um bloco de memória.
Uma trava impede que duas threads mudem o mesmo número ao mesmo tempo.
@@ 7 2
`rt_alloc`, `rt_mem_load`, `rt_mem_store` e `rt_free` trabalham com memória crua. Cada palavra tem 8 bytes.

## Tarefas: async e await
@@ 7 4
## Servidor e cliente web em um programa
@@ 7 6
## Um banco de dados

`mod sqlite` é um pequeno motor SQL escrito em MINK. Cada chamada recebe o banco e o devolve.
@@ 7 8
## Chamar o Windows diretamente

Qualquer função de uma biblioteca do Windows pode ser chamada. Você carrega a biblioteca, acha a função, coloca os
argumentos em um bloco de pelo menos quatro palavras e diz quantos são. Isto pergunta a largura da tela.
@@ 7 10
## É rápido?

O compilador escreve código de máquina diretamente. Código com arrays e contas é muitas vezes mais rápido que Python e
ainda mais lento que Go e Rust; os números estão na página de desempenho.

A seguir: [trabalhar como um profissional](08-professional.md).
@@ 8 0
# 8. Trabalhar como um profissional

## As ferramentas

| Comando | O que faz |
| --- | --- |
| `mink run main.mink` | compilar e executar |
| `mink build main.mink` | gerar `main.exe` |
| `mink check main.mink` | achar erros sem compilar |
| `mink test main.mink` | executar as funções chamadas `test_*` |
| `mink fmt .` | pôr os arquivos da pasta no único formato do MINK |
| `mink explain E-S10` | o que um código de erro significa |
| `mink repl` | testar linha a linha |
| `mink lsp` | o servidor de linguagem usado pelos editores |

## Testes
@@ 8 2
Execute `mink test main.mink` para rodar `test_double`.

## Um projeto maior

Mantenha `main.mink` curto e coloque cada assunto em seu arquivo com `mod`. `mink init` escreve um `mink.toml` que dá
nome ao projeto e às dependências; `mink add`, `mink install` e `mink update` cuidam delas, e `mink env` mantém
conjuntos de pacotes separados.

## Hábitos que compensam

- Libere o texto onde o criou, ou entregue-o a um único dono que o faça.
- Prefira parâmetros `&Str` em funções que só leem.
- Dê nome com `const` a todo número escolhido por você.
- Rode `mink fmt` e `mink test` antes de compartilhar código.
- Quando um programa parar com um código de execução, use `mink explain`: a mensagem indica a linha.

## Na próxima versão

Isto está no repositório e não na 1.0.5:

- **Janelas com botões** (`mod ui`), ícone na bandeja e menus, desenhados pelo próprio MINK.
- **`mink build --debug`**, para o Visual Studio ou o VS Code percorrerem seu código passo a passo.
- **`mink doc`**, documentação a partir dos seus comentários.
- **Arquivos de pacote** (`mink pack`, `mink search`) e `mod cli`, `mod ini`, `mod winreg`, `mod clip`, `mod html`.

## Cola rápida

| Escreva | Significa |
| --- | --- |
| `let x = 1;` | um valor que não muda |
| `let mut y = 1;` | um valor que pode mudar |
| `fn f(a: Int) -> Int {}` | uma função |
| `if c {} else {}` | uma decisão |
| `for i in 0..n {}` | um laço contado |
| `while c {}` | um laço com condição |
| `match v { p => e, }` | escolher um caso |
| `struct S { a: Int }` | seu próprio registro |
| `enum E { A, B(Int) }` | uma entre várias formas |
| `mod name;` | carregar um arquivo ou módulo |
| `defer { }` | executar ao sair do bloco |
| `&x  *r` | emprestar, e ler pelo empréstimo |

Para continuar: a galeria de exemplos, o guia da linguagem e a referência da biblioteca padrão. Se algo quebrar ou não
ficar claro, abra uma issue pela página de relato.
