@@ 1 0
# 1. Votre premier programme

Ce cours part de zéro et va jusqu’aux threads, à une base de données, à un serveur web et aux appels directs à Windows.
La suite de tests exécute chaque programme complet, et la sortie affichée dessous est celle qu’il a produite.

Il vous faut Windows 10 ou plus récent, 64 bits, et un éditeur de texte. Aucun autre outil.

## Qu’est-ce qu’un programme

Un programme est un fichier texte contenant des instructions. Le **compilateur**, `mink`, lit le fichier et en fait un
`.exe` que Windows peut exécuter seul.

## Installer

Téléchargez l’installateur depuis la page de téléchargement et lancez-le, ou, si vous avez Node.js :
@@ 1 1
Ouvrez un nouveau terminal et vérifiez :
@@ 1 2
## Bonjour

Enregistrez ceci sous `hello.mink` :
@@ 1 4
Exécutez-le :
@@ 1 5
Ou compilez un programme que vous pouvez donner à quelqu’un d’autre :
@@ 1 6
Le sens de chaque partie :

- `fn main()` est une **fonction** nommée `main`. Tout programme commence là.
- `{ }` contient les instructions de la fonction.
- `rt_print_str("...")` affiche un texte sur sa propre ligne. Les noms `rt_` font partie du langage.
- Chaque instruction se termine par `;`.
- `//` commence un commentaire, une note pour les lecteurs que le compilateur ignore.

## Quand quelque chose ne va pas

Le compilateur explique les erreurs avec un code. Ce programme utilise un nom qui n’existe pas :
@@ 1 8
Lisez le sens d’un code avec :
@@ 1 9
Suite : [valeurs, décisions et boucles](02-basics.md).
@@ 2 0
# 2. Valeurs, décisions, boucles et fonctions

## Valeurs et noms

`let` donne un nom à une valeur. Un nom ne peut pas changer, sauf si vous écrivez `mut` (modifiable).
@@ 2 2
Les types de base :

| Type | Contient | Exemple | S’affiche avec |
| --- | --- | --- | --- |
| `Int` | nombres entiers sur 64 bits | `42` | `rt_print_int` |
| `Bool` | oui ou non | `true` | `rt_str_from_bool`, puis `rt_print_str` |
| `Float` | nombres à virgule | `2.5` | `rt_print_float` |
| `Str` | texte | `"mink"` | `rt_print_str` |

Le compilateur déduit le type. Vous pouvez aussi l’écrire : `let n: Int = 3;`.

## Calculs et comparaisons
@@ 2 4
`/` entre nombres entiers abandonne le reste, et `%` donne le reste.

## Décisions
@@ 2 6
`if` peut aussi produire une valeur : `let sign = if n < 0 { -1 } else { 1 };`

## Boucles

`for` parcourt un intervalle. `0..3` s’arrête avant 3 ; `0..=3` l’inclut. `while` répète tant que la condition est vraie.
`loop` répète jusqu’à `break`. `continue` passe au tour suivant.
@@ 2 8
## Fonctions

Une fonction reçoit des valeurs et peut en rendre une. Indiquez les types des paramètres et du résultat avec `->`.
@@ 2 10
Une fonction peut s’appeler elle-même (récursion) :
@@ 2 12
## Le code de sortie

`main` peut renvoyer un nombre. `0` signifie succès ; d’autres programmes et scripts peuvent le lire.
@@ 2 14
À vous : affichez les nombres de 1 à 30, mais `-1` à la place des multiples de 3.

Suite : [texte et mémoire](03-memory.md).
@@ 3 0
# 3. Texte et mémoire

Ce chapitre présente la seule règle qui surprend : **vous libérez ce que vous allouez**. MINK n’a pas de ramasse-miettes.
En échange, les programmes restent petits et prévisibles, et le compilateur comme l’exécution vous préviennent quand
vous vous trompez.

## Deux sortes de texte

Un littéral comme `"hello"` fait partie du programme. Un texte *fabriqué pendant l’exécution* (assemblé, converti, lu
dans un fichier) occupe de la mémoire et appartient à celui qui le détient.
@@ 3 2
Les nombres deviennent du texte avec `rt_str_from_int`, `rt_str_from_float` et `rt_str_from_bool` :
@@ 3 4
Notez l’ordre : `n` est utilisé, puis libéré. Ne passez jamais une chaîne tout juste créée directement à un autre appel,
car rien n’aurait alors de nom pour la libérer.

## Oublier de libérer

Ce programme fuit. Il s’exécute, puis s’arrête avec l’erreur E-R06 et le code de sortie 106 :
@@ 3 6
## Propriété : un seul propriétaire à la fois

Passer un texte à votre propre fonction l’y **déplace**. L’utiliser ensuite est une erreur de compilation :
@@ 3 8
Pour qu’une fonction regarde sans prendre, empruntez avec `&` et lisez avec `*` :
@@ 3 10
Les fonctions intégrées qui ne font que lire (`rt_print_str`, `rt_str_len`, `rt_str_byte`, `rt_str_eq`) empruntent : vous
pouvez continuer à utiliser le texte. Une fonction qui renvoie un texte en donne la propriété à l’appelant.

## Un nettoyage impossible à oublier : defer

`defer { ... }` s’exécute quand on quitte le bloc, de quelque façon que ce soit :
@@ 3 12
Pour que `defer` libère quelque chose qui vous appartient, confiez-le-lui avec `defer move` :
@@ 3 14
## Regarder à l’intérieur d’un texte
@@ 3 16
Suite : [vos propres types](04-data.md).
@@ 4 0
# 4. Vos propres types

## Tableaux

Un nombre fixe de valeurs d’un même type. Lire hors d’un tableau arrête le programme au lieu de lire n’importe quoi.
@@ 4 2
## Structures : des valeurs qui vont ensemble
@@ 4 4
## Tuples

Quelques valeurs sans nommer de type :
@@ 4 6
## Énumérations : une forme parmi plusieurs

Une variante peut porter des données. `match` choisit le cas, et le compilateur vérifie qu’aucun n’est oublié.
@@ 4 8
## match sur des nombres

Les motifs peuvent être des listes ou des intervalles, avec une condition. `_` signifie tout le reste.
@@ 4 10
## Généricité : une fonction, plusieurs types
@@ 4 12
## Fermetures : de petites fonctions sur place
@@ 4 14
Suite : [collections et modules](05-collections-modules.md).
@@ 5 0
# 5. Collections et modules

## Vec : une liste qui grandit

Une collection est une poignée que vous devez libérer. Les opérations qui peuvent la déplacer vous la rendent :
affectez donc toujours le résultat.
@@ 5 2
## Map : chercher par clé
@@ 5 4
## Set : chaque valeur une seule fois
@@ 5 6
## Répartir un programme en fichiers

`mod name;` charge `name.mink` depuis le même dossier. `pub` marque ce qu’un module montre aux autres.

`shapes.mink` :
@@ 5 7
`main.mink`, à côté :
@@ 5 9
Tous les modules partagent un seul espace de noms : deux modules ne peuvent donc pas définir une fonction de même nom.
À partir de la version qui suit la 1.0.5, un élément non marqué `pub` dans un tel module ne peut pas être nommé
`shapes::item`.

## La bibliothèque standard

Le même `mod` charge les modules fournis avec MINK :

| Module | Pour |
| --- | --- |
| `strings` | chercher, découper, rogner, remplacer |
| `math` | puissances, racines, bornes, plus grand commun diviseur |
| `collections` | d’autres aides pour listes, tables et ensembles |
| `filesystem` | fichiers, dossiers, chemins |
| `json`, `csv`, `encoding` | formats courants |
| `time`, `random` | horloges et nombres aléatoires |
| `process`, `environment` | autres programmes et réglages |
| `threads`, `tasks` | faire plusieurs choses à la fois |
| `network`, `http`, `httpserver`, `tls` | le réseau |
| `sqlite` | une petite base de données |
| `hashing`, `crypto`, `zlib`, `zip` | hachages et compression |

Chaque fonction figure dans la référence de la bibliothèque standard.

Suite : [travailler avec la bibliothèque standard](06-standard-library.md).
@@ 6 0
# 6. Le travail courant

Beaucoup de fonctions de la bibliothèque **prennent** le texte que vous leur passez. S’il vous le faut encore,
donnez-leur une copie avec `rt_str_concat(text, "")`.

## Texte
@@ 6 2
## Mathématiques
@@ 6 4
## Fichiers

Écrire, lire, puis supprimer. Le texte lu est à vous de libérer.
@@ 6 6
## JSON

Le document analysé vit dans un bloc de mémoire que vous fournissez, appelé arène.
@@ 6 8
## Arguments de la ligne de commande
@@ 6 10
Essayez `mink build` puis `.\main.exe --verbose --out data.txt`. `mod cli` arrive avec la version qui suit la 1.0.5.

## Nombres aléatoires et vérifications

Une graine rend les nombres aléatoires reproductibles. `assert` arrête le programme quand une chose n’est pas vraie.
@@ 6 12
## Lancer un autre programme
@@ 6 14
Suite : [MINK avancé](07-advanced.md).
@@ 7 0
# 7. MINK avancé

## Threads

Un thread exécute une fonction en parallèle du reste du programme. Il reçoit l’adresse d’un bloc de mémoire.
Un verrou empêche deux threads de modifier le même nombre en même temps.
@@ 7 2
`rt_alloc`, `rt_mem_load`, `rt_mem_store` et `rt_free` manipulent la mémoire brute. Chaque mot fait 8 octets.

## Tâches : async et await
@@ 7 4
## Un serveur et un client web dans un programme
@@ 7 6
## Une base de données

`mod sqlite` est un petit moteur SQL écrit en MINK. Chaque appel prend la base et la rend.
@@ 7 8
## Appeler Windows directement

Toute fonction d’une bibliothèque Windows peut être appelée. Vous chargez la bibliothèque, trouvez la fonction, placez
les arguments dans un bloc d’au moins quatre mots et indiquez leur nombre. Ceci demande la largeur de l’écran.
@@ 7 10
## Est-ce rapide ?

Le compilateur écrit directement du code machine. Le code sur tableaux et calculs est bien plus rapide que Python et
encore plus lent que Go et Rust ; la page des performances donne les chiffres.

Suite : [travailler comme un professionnel](08-professional.md).
@@ 8 0
# 8. Travailler comme un professionnel

## Les outils

| Commande | Effet |
| --- | --- |
| `mink run main.mink` | compiler et exécuter |
| `mink build main.mink` | écrire `main.exe` |
| `mink check main.mink` | trouver les erreurs sans compiler |
| `mink test main.mink` | lancer les fonctions nommées `test_*` |
| `mink fmt .` | mettre les fichiers du dossier dans l’unique format MINK |
| `mink explain E-S10` | le sens d’un code d’erreur |
| `mink repl` | essayer ligne par ligne |
| `mink lsp` | le serveur de langage des éditeurs |

## Tests
@@ 8 2
Lancez `mink test main.mink` pour exécuter `test_double`.

## Un projet plus grand

Gardez `main.mink` court et placez chaque sujet dans son fichier avec `mod`. `mink init` écrit un `mink.toml` qui nomme
le projet et ses dépendances ; `mink add`, `mink install` et `mink update` les gèrent, et `mink env` sépare les jeux de
paquets.

## Les bonnes habitudes

- Libérez le texte là où vous l’avez créé, ou confiez-le à un seul propriétaire qui le fera.
- Préférez des paramètres `&Str` pour les fonctions qui ne font que lire.
- Donnez un nom avec `const` à chaque nombre arbitraire.
- Lancez `mink fmt` et `mink test` avant de partager du code.
- Quand un programme s’arrête avec un code d’exécution, utilisez `mink explain` : le message indique la ligne.

## Dans la prochaine version

Ceci est dans le dépôt mais pas dans la 1.0.5 :

- **Des fenêtres avec boutons** (`mod ui`), une icône de zone de notification et des menus, dessinés par MINK.
- **`mink build --debug`**, pour avancer pas à pas dans votre code avec Visual Studio ou VS Code.
- **`mink doc`**, une documentation tirée de vos commentaires.
- **Fichiers de paquet** (`mink pack`, `mink search`) et `mod cli`, `mod ini`, `mod winreg`, `mod clip`, `mod html`.

## Aide-mémoire

| Écrire | Signification |
| --- | --- |
| `let x = 1;` | une valeur qui ne change pas |
| `let mut y = 1;` | une valeur qui le peut |
| `fn f(a: Int) -> Int {}` | une fonction |
| `if c {} else {}` | une décision |
| `for i in 0..n {}` | une boucle comptée |
| `while c {}` | une boucle avec condition |
| `match v { p => e, }` | choisir un cas |
| `struct S { a: Int }` | votre propre enregistrement |
| `enum E { A, B(Int) }` | une forme parmi plusieurs |
| `mod name;` | charger un fichier ou un module |
| `defer { }` | exécuter en quittant le bloc |
| `&x  *r` | emprunter, et lire à travers l’emprunt |

Pour continuer : la galerie d’exemples, le guide du langage et la référence de la bibliothèque standard. Si quelque
chose ne marche pas ou reste obscur, ouvrez un ticket depuis la page de signalement.
