@@ 1 0
# 1. Tu primer programa

Este curso empieza desde cero y termina con hilos, una base de datos, un servidor web y llamadas directas a Windows.
La batería de pruebas ejecuta cada programa completo, y la salida que aparece debajo es la que imprimió.

Necesitas Windows 10 o posterior, de 64 bits, y un editor de texto. Ninguna otra herramienta.

## Qué es un programa

Un programa es un archivo de texto con instrucciones. El **compilador**, `mink`, lee el archivo y lo convierte en un
`.exe` que Windows puede ejecutar por sí solo.

## Instalar

Descarga el instalador desde la página de descarga y ejecútalo o, si tienes Node.js:
@@ 1 1
Abre una terminal nueva y comprueba:
@@ 1 2
## Hola

Guarda esto como `hello.mink`:
@@ 1 4
Ejecútalo:
@@ 1 5
O compila un programa que puedas dar a otra persona:
@@ 1 6
Qué significa cada parte:

- `fn main()` es una **función** llamada `main`. Todo programa empieza ahí.
- `{ }` contiene las instrucciones de la función.
- `rt_print_str("...")` imprime un texto en su propia línea. Los nombres `rt_` vienen incluidos en el lenguaje.
- Cada instrucción termina con `;`.
- `//` empieza un comentario, una nota para las personas que el compilador ignora.

## Cuando algo está mal

El compilador explica los errores con un código. Este programa usa un nombre que no existe:
@@ 1 8
Lee qué significa un código con:
@@ 1 9
Siguiente: [valores, decisiones y bucles](02-basics.md).
@@ 2 0
# 2. Valores, decisiones, bucles y funciones

## Valores y nombres

`let` da un nombre a un valor. Un nombre no puede cambiar a menos que digas `mut` (mutable).
@@ 2 2
Los tipos básicos:

| Tipo | Contiene | Ejemplo | Se imprime con |
| --- | --- | --- | --- |
| `Int` | números enteros de 64 bits | `42` | `rt_print_int` |
| `Bool` | sí o no | `true` | `rt_str_from_bool` y luego `rt_print_str` |
| `Float` | números con decimales | `2.5` | `rt_print_float` |
| `Str` | texto | `"mink"` | `rt_print_str` |

El compilador deduce el tipo. También puedes escribirlo: `let n: Int = 3;`.

## Aritmética y comparaciones
@@ 2 4
`/` entre enteros descarta el resto, y `%` da el resto.

## Decisiones
@@ 2 6
`if` también puede producir un valor: `let sign = if n < 0 { -1 } else { 1 };`

## Bucles

`for` recorre un rango. `0..3` se detiene antes del 3; `0..=3` lo incluye. `while` repite mientras algo sea cierto.
`loop` repite hasta `break`. `continue` salta a la siguiente vuelta.
@@ 2 8
## Funciones

Una función recibe valores y puede devolver uno. Escribe los tipos de los parámetros y del resultado con `->`.
@@ 2 10
Las funciones pueden llamarse a sí mismas (recursión):
@@ 2 12
## El código de salida

`main` puede devolver un número. `0` significa éxito; otros programas y scripts pueden leerlo.
@@ 2 14
Pruébalo: imprime los números del 1 al 30, pero imprime `-1` en lugar de los múltiplos de 3.

Siguiente: [texto y memoria](03-memory.md).
@@ 3 0
# 3. Texto y memoria

Este capítulo trata la única regla que sorprende: **tú liberas lo que reservas**. MINK no tiene recolector de basura.
A cambio, los programas son pequeños y predecibles, y el compilador y el entorno de ejecución te avisan cuando
te equivocas.

## Dos clases de texto

Un literal como `"hello"` forma parte del programa. El texto que se *crea durante la ejecución* (unido, convertido,
leído de un archivo) ocupa memoria y pertenece a quien lo tenga.
@@ 3 2
Los números se convierten en texto con `rt_str_from_int`, `rt_str_from_float` y `rt_str_from_bool`:
@@ 3 4
Fíjate en el orden: `n` se usa y luego se libera. No pases nunca una cadena recién creada directamente a otra llamada,
porque entonces nada tiene un nombre con el que liberarla.

## Olvidar liberar

Este programa tiene una fuga. Se ejecuta y luego se detiene con el error E-R06 y el código de salida 106:
@@ 3 6
## Propiedad: un solo dueño a la vez

Pasar un texto a tu propia función lo **mueve** allí. Usarlo después es un error de compilación:
@@ 3 8
Para que una función mire sin quedarse con el valor, préstalo con `&` y léelo con `*`:
@@ 3 10
Las funciones integradas que solo leen (`rt_print_str`, `rt_str_len`, `rt_str_byte`, `rt_str_eq`) toman prestado, así que
puedes seguir usando el texto. Una función que devuelve texto entrega la propiedad a quien la llama.

## Limpieza que no puedes olvidar: defer

`defer { ... }` se ejecuta al salir del bloque, se salga como se salga:
@@ 3 12
Para que `defer` libere algo que es tuyo, entrégaselo con `defer move`:
@@ 3 14
## Mirar dentro del texto
@@ 3 16
Siguiente: [tus propios tipos](04-data.md).
@@ 4 0
# 4. Tus propios tipos

## Arreglos

Un número fijo de valores del mismo tipo. Leer fuera de un arreglo detiene el programa en lugar de leer basura.
@@ 4 2
## Estructuras: valores que van juntos
@@ 4 4
## Tuplas

Unos pocos valores sin dar nombre a un tipo:
@@ 4 6
## Enumeraciones: una de varias formas

Una variante puede llevar datos. `match` elige el caso, y el compilador comprueba que los has cubierto todos.
@@ 4 8
## match con números

Los patrones pueden ser listas o rangos, y pueden tener una condición. `_` significa cualquier otra cosa.
@@ 4 10
## Genéricos: una función, muchos tipos
@@ 4 12
## Clausuras: funciones pequeñas al momento
@@ 4 14
Siguiente: [colecciones y módulos](05-collections-modules.md).
@@ 5 0
# 5. Colecciones y módulos

## Vec: una lista que crece

Una colección es un manejador que debes liberar. Las operaciones que pueden moverla te devuelven el manejador,
así que asigna siempre el resultado.
@@ 5 2
## Map: buscar por clave
@@ 5 4
## Set: cada valor una sola vez
@@ 5 6
## Dividir un programa en archivos

`mod name;` carga `name.mink` de la misma carpeta. `pub` marca lo que un módulo muestra a los demás.

`shapes.mink`:
@@ 5 7
`main.mink`, a su lado:
@@ 5 9
Todos los módulos comparten un espacio de nombres, así que dos módulos no pueden definir una función con el mismo
nombre. A partir de la versión posterior a la 1.0.5, un elemento sin `pub` en un módulo así no se puede nombrar como
`shapes::item`.

## La biblioteca estándar

El mismo `mod` carga los módulos que vienen con MINK:

| Módulo | Para |
| --- | --- |
| `strings` | buscar, cortar, recortar, reemplazar |
| `math` | potencias, raíces, límites, máximo común divisor |
| `collections` | más ayudas para listas, mapas y conjuntos |
| `filesystem` | archivos, carpetas, rutas |
| `json`, `csv`, `encoding` | formatos comunes |
| `time`, `random` | relojes y números aleatorios |
| `process`, `environment` | otros programas y ajustes |
| `threads`, `tasks` | hacer varias cosas a la vez |
| `network`, `http`, `httpserver`, `tls` | la red |
| `sqlite` | una base de datos pequeña |
| `hashing`, `crypto`, `zlib`, `zip` | hashes y compresión |

Todas las funciones están en la referencia de la biblioteca estándar.

Siguiente: [trabajar con la biblioteca estándar](06-standard-library.md).
@@ 6 0
# 6. El trabajo diario

Muchas funciones de la biblioteca **se quedan** con el texto que les pasas. Si lo vas a necesitar otra vez, dales una
copia con `rt_str_concat(text, "")`.

## Texto
@@ 6 2
## Matemáticas
@@ 6 4
## Archivos

Escribir, leer y luego borrar. El texto que lees te toca liberarlo.
@@ 6 6
## JSON

El documento analizado vive en un bloque de memoria que tú aportas, llamado arena.
@@ 6 8
## Argumentos de la línea de órdenes
@@ 6 10
Prueba `mink build` y luego `.\main.exe --verbose --out data.txt`. `mod cli` llega con la versión posterior a la
1.0.5.

## Números aleatorios y comprobaciones

Una semilla hace que los números aleatorios se puedan repetir. `assert` detiene el programa cuando algo no es cierto.
@@ 6 12
## Ejecutar otro programa
@@ 6 14
Siguiente: [MINK avanzado](07-advanced.md).
@@ 7 0
# 7. MINK avanzado

## Hilos

Un hilo ejecuta una función en paralelo con el resto del programa. Recibe la dirección de un bloque de memoria.
Un cerrojo impide que dos hilos cambien el mismo número a la vez.
@@ 7 2
`rt_alloc`, `rt_mem_load`, `rt_mem_store` y `rt_free` trabajan con memoria directa. Cada palabra ocupa 8 bytes.

## Tareas: async y await
@@ 7 4
## Un servidor y un cliente web en un programa
@@ 7 6
## Una base de datos

`mod sqlite` es un pequeño motor SQL escrito en MINK. Cada llamada toma la base de datos y la devuelve.
@@ 7 8
## Llamar a Windows directamente

Se puede llamar a cualquier función de una biblioteca de Windows. Cargas la biblioteca, buscas la función, pones los
argumentos en un bloque de al menos cuatro palabras y dices cuántos son. Esto pide el ancho de la pantalla.
@@ 7 10
## ¿Qué velocidad tiene?

El compilador escribe directamente código máquina. El código de arreglos y aritmética es muchas veces más rápido que
Python y todavía más lento que Go y Rust; la página de rendimiento tiene las cifras.

Siguiente: [trabajar como un profesional](08-professional.md).
@@ 8 0
# 8. Trabajar como un profesional

## Las herramientas

| Orden | Qué hace |
| --- | --- |
| `mink run main.mink` | compilar y ejecutar |
| `mink build main.mink` | crear `main.exe` |
| `mink check main.mink` | buscar errores sin compilar |
| `mink test main.mink` | ejecutar las funciones llamadas `test_*` |
| `mink fmt .` | dar a los archivos de la carpeta el único formato de MINK |
| `mink explain E-S10` | qué significa un código de error |
| `mink repl` | probar cosas línea a línea |
| `mink lsp` | el servidor de lenguaje que usan los editores |

## Pruebas
@@ 8 2
Ejecuta `mink test main.mink` para lanzar `test_double`.

## Un proyecto más grande

Mantén `main.mink` corto y pon cada tema en su archivo con `mod`. `mink init` escribe un `mink.toml` que nombra el
proyecto y sus dependencias; `mink add`, `mink install` y `mink update` las gestionan, y `mink env` mantiene
conjuntos de paquetes separados.

## Costumbres que compensan

- Libera el texto donde lo creaste, o dáselo a un único dueño que lo haga.
- Prefiere parámetros `&Str` en las funciones que solo leen.
- Da nombre con `const` a cada número inventado.
- Ejecuta `mink fmt` y `mink test` antes de compartir código.
- Cuando un programa se detenga con un código de ejecución, usa `mink explain`: el mensaje indica la línea.

## En la próxima versión

Esto está en el repositorio y no en la 1.0.5:

- **Ventanas con botones** (`mod ui`), icono en la bandeja y menús emergentes, dibujados por MINK.
- **`mink build --debug`**, para que Visual Studio o VS Code recorran tu código paso a paso.
- **`mink doc`**, documentación a partir de tus comentarios.
- **Archivos de paquete** (`mink pack`, `mink search`) y `mod cli`, `mod ini`, `mod winreg`, `mod clip`, `mod html`.

## Resumen rápido

| Escribe | Significa |
| --- | --- |
| `let x = 1;` | un valor que no cambia |
| `let mut y = 1;` | un valor que sí puede |
| `fn f(a: Int) -> Int {}` | una función |
| `if c {} else {}` | una decisión |
| `for i in 0..n {}` | un bucle contado |
| `while c {}` | un bucle con condición |
| `match v { p => e, }` | elegir un caso |
| `struct S { a: Int }` | tu propio registro |
| `enum E { A, B(Int) }` | una de varias formas |
| `mod name;` | cargar un archivo o módulo |
| `defer { }` | ejecutar al salir del bloque |
| `&x  *r` | prestar, y leer a través del préstamo |

Para seguir: la galería de ejemplos, la guía del lenguaje y la referencia de la biblioteca estándar. Si algo falla o no
se entiende, abre una incidencia desde la página de informes.
