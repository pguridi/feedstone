# Taxonomy

What an article or a feed can be about, in feedstone. The list ships with the app as `crates/core/src/starter/topics.json`, and a test keeps it equal to the table below.

The catalogue uses it now (`docs/catalogue.md`). In phase 2 it is also the fixed list from which articles get their topics: AI must choose from it, and without a key an article is compared with the definitions. Whatever does not fit is a tag, which is free.

## Rules of the list

- **Two levels, never more.** A topic below the first level is a topic like any other: an article about Rust gets `rust`, and shows up under Programming because of that.
- **IDs are English and never change.** Labels will be stored under them. A name or a definition may be improved. A topic that is no longer wanted is left out of new choices, and its ID is not used again for something else.
- **A new topic needs enough to read.** Add one when several feeds in more than one language would have it as their main topic, or many articles each week. Until then a tag is enough. Several topics of today have only one feed: they are looked at again before the first label is stored, because after that their IDs stay.
- **Topics know no language and no place.** A post in Portuguese about Go gets `go`. Local news gets `news`, and the country stands in its own field.
- **A topic is about the subject.** What kind of text it is (a review, an interview, a podcast), how good it is, and which side it takes are not topics.

## Which one to choose

A feed or an article has one main topic, and at most two more.

1. Ask what it is about for the person who reads it, not what the author's profession is or what the site is called.
2. Take the narrow topic when most of it fits. Take the one above when it spreads over several.
3. Add another topic only when somebody who follows that topic would want this too. The one above the main topic is never added: it follows from it.
4. When two fit equally well, the more unusual one goes first: it says more.

Doubtful cases:

| Case | Choice |
|---|---|
| A general newspaper, or one with every section | `news`. Mostly governments and parties: `politics`. Mostly other countries, seen from where it is written: `world_news` |
| A new law on technology | `digital_rights` when it is about the internet, `ai_society` when it is about AI, `privacy` when it is about personal data |
| A new phone, or how to use an app | `technology` or below it. For people who write software: `programming` or below it |
| A new AI model | `ai`. A paper or how it was trained: `ai_research`. What it does to jobs or schools: `ai_society`. Writing code with AI: `programming` |
| A leak or an attack | `security`. The people behind it, or fraud: `cybercrime`. Watching people: `privacy` |
| Raspberry Pi and Arduino | `making`. A server at home: `self_hosting` |
| A telescope or a rocket | `space`. Aircraft: `aviation` |
| Weather and earthquakes | `earth_science`. The warming of the planet: `climate` |
| The mind | `psychology` when it is research, `mental_health` when it is about feeling well |
| Food | `recipes` to cook, `nutrition` for what it does to the body, `food` for the rest |
| Bicycles | `cycling` for races, `urban_mobility` in the city, `outdoors` for long journeys |
| Mountains | `outdoor_sports` for climbing, `outdoors` for walking |
| Hotels and airlines | `travel_industry` as a business, `travel` for the traveller, `aviation` for the aircraft |
| A city | `architecture` for buildings, `urban_mobility` for streets and transport, `politics` for its government |
| A film from a book | `film`. The book: `books` |
| Comics | `comics`, in every language. Japanese ones: `anime` |
| Football | `football` is the one with the round ball. The American one is `sports` |
| Essays on many subjects | `culture` |

## The starter lists

The 8 topics of `starter.rs` keep working. In this list they are:

- `programming`, `ai`, `security`, `linux` and `science`: the same ID, on the first level.
- `web`: the same ID, below `programming`.
- `space`: the same ID, below `science`.
- `tech_news`: `technology`.

## The topics

In the order in which they are shown. The definitions are in English because the AI and the embedding read them, whatever the language of the article.

### News and politics

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `news` | News and politics | Noticias y política | Notícias e política | Current events of public interest: what happened, and what governments, parties and countries do. |
| `world_news` | World | Internacional | Mundo | Events in other countries, wars, diplomacy and foreign policy. |
| `politics` | Politics | Política | Política | Governments, parties, elections, laws in the making, and political opinion. |
| `law` | Law and courts | Derecho y tribunales | Direito e tribunais | Courts, rulings, judges and what laws mean. |
| `fact_checking` | Fact-checking | Verificación | Checagem de fatos | Checks of claims, rumours and false pictures. |

### Business and economy

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `business` | Business and economy | Economía y empresas | Economia e negócios | Companies, markets, trade, money and jobs. |
| `economy` | Economy | Economía | Economia | Growth, prices, trade, central banks, and how economists explain them. |
| `personal_finance` | Personal finance | Finanzas personales | Finanças pessoais | Saving, investing, housing loans and taxes for a household. |
| `startups` | Startups | Startups | Startups | New companies, founders and venture capital. |
| `marketing` | Marketing and advertising | Marketing y publicidad | Marketing e publicidade | Brands, campaigns, advertising and how things are sold. |
| `work` | Work and careers | Trabajo y carrera | Trabalho e carreira | Life at work, managing people, finding a job and labour rights. |

### Society

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `society` | Society | Sociedad | Sociedade | How people live together: rights, inequality, identity, beliefs and public debate. |
| `human_rights` | Human rights | Derechos humanos | Direitos humanos | Abuses, freedoms, refugees, and those who defend them. |
| `gender` | Gender and LGBTQ | Género y LGBTQ | Gênero e LGBTQ | Feminism, equality between women and men, and the lives of LGBTQ people. |
| `race` | Race and ethnicity | Raza y etnia | Raça e etnia | Racism, and the lives of Black, Indigenous and other communities. |
| `religion` | Religion | Religión | Religião | Churches, faiths, belief and their place in public life. |
| `media` | Media and journalism | Medios y periodismo | Mídia e jornalismo | Newspapers, broadcasters, platforms and the work of journalists. |

### Technology

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `technology` | Technology | Tecnología | Tecnologia | Devices, apps, the internet, and the companies behind them, for people who use them. |
| `gadgets` | Gadgets | Dispositivos | Dispositivos | Phones, computers and other devices: news, reviews and buying advice. |
| `apple` | Apple | Apple | Apple | Products, apps and business of Apple. |
| `digital_rights` | Digital rights | Derechos digitales | Direitos digitais | Laws and disputes about the internet, free speech, copyright and big platforms. |
| `internet_culture` | Internet culture | Cultura de internet | Cultura da internet | Social networks, trends, creators, and how life online changes people. |

### Programming

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `programming` | Programming | Programación | Programação | Writing and running software: languages, tools and craft, for people who build it. |
| `web` | Web development | Desarrollo web | Desenvolvimento web | Building websites and web apps: HTML, CSS, browsers, accessibility and WordPress. |
| `rust` | Rust | Rust | Rust | The Rust programming language and what is built with it. |
| `python` | Python | Python | Python | The Python programming language and what is built with it. |
| `javascript` | JavaScript | JavaScript | JavaScript | JavaScript and TypeScript, their frameworks and Node.js. |
| `go` | Go | Go | Go | The Go programming language and what is built with it. |
| `java` | Java | Java | Java | Java, Kotlin and other languages of the JVM. |
| `dotnet` | .NET | .NET | .NET | C# and the other languages and tools of .NET. |
| `mobile_development` | Mobile development | Desarrollo móvil | Desenvolvimento móvel | Building apps for Android, iPhone and other mobile devices. |
| `databases` | Databases | Bases de datos | Bancos de dados | Storing and querying data: PostgreSQL, SQLite and others. |
| `cloud` | Cloud and operations | Nube y operaciones | Nuvem e operações | Servers, containers, networks, and keeping services running. |
| `software_craft` | Software craft | Oficio del software | Ofício do software | Design of software, teams, testing, and the career of an engineer. |

### Artificial intelligence

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `ai` | Artificial intelligence | Inteligencia artificial | Inteligência artificial | Machine learning and language models: how they work, what they do and what they change. |
| `ai_research` | AI research | Investigación en IA | Pesquisa em IA | New models, papers, training and evaluation. |
| `ai_society` | AI and society | IA y sociedad | IA e sociedade | Effects of AI on work, politics and daily life, its risks and its rules. |

### Security and privacy

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `security` | Security and privacy | Seguridad y privacidad | Segurança e privacidade | Attacks on computers and data, and how to protect both. |
| `privacy` | Privacy | Privacidad | Privacidade | Surveillance, personal data, encryption and data protection law. |
| `cybercrime` | Cybercrime | Cibercrimen | Cibercrime | Fraud, break-ins, extortion, and the people behind them. |

### Linux and open source

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `linux` | Linux and open source | Linux y código abierto | Linux e código aberto | Linux systems and free software, from desktops to servers. |
| `self_hosting` | Self-hosting | Servidores en casa | Servidores em casa | Running your own services, a home server and home automation. |
| `open_source` | Open source | Código abierto | Código aberto | Free software projects, their communities, licences and politics. |

### Design and architecture

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `design` | Design and architecture | Diseño y arquitectura | Design e arquitetura | The shape of buildings, objects, screens and brands. |
| `architecture` | Architecture | Arquitectura | Arquitetura | Buildings, cities as built space, and those who design them. |
| `ux` | User experience | Experiencia de usuario | Experiência do usuário | Design of apps and websites, and research with their users. |
| `graphic_design` | Graphic design | Diseño gráfico | Design gráfico | Brands, logos, type, posters and packaging. |

### Science

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `science` | Science | Ciencia | Ciência | Research and discoveries about nature and people, explained. |
| `space` | Space | Espacio | Espaço | Astronomy, rockets, space missions and other worlds. |
| `physics` | Physics | Física | Física | Matter, energy, forces and the laws of nature. |
| `mathematics` | Mathematics | Matemáticas | Matemática | Numbers, proofs, puzzles and those who love them. |
| `biology` | Biology | Biología | Biologia | Living things, genes, evolution and the brain as an organ. |
| `psychology` | Psychology | Psicología | Psicologia | Mind and behaviour as science studies them. |
| `earth_science` | Earth science | Ciencias de la Tierra | Ciências da Terra | Geology, oceans, weather and earthquakes. |

### Environment

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `environment` | Environment | Medio ambiente | Meio ambiente | The state of the planet, and what is done to protect it. |
| `climate` | Climate | Clima | Clima | Climate change: science, policy and effects. |
| `nature` | Nature and wildlife | Naturaleza y fauna | Natureza e fauna | Animals, plants, forests, seas, and their conservation. |
| `energy` | Energy | Energía | Energia | Electricity, renewables, oil, gas and nuclear power. |

### Health

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `health` | Health | Salud | Saúde | Staying well and being ill: medicine, food, mind and body. |
| `medicine` | Medicine | Medicina | Medicina | Diseases, treatments, hospitals and public health. |
| `nutrition` | Nutrition | Nutrición | Nutrição | What food does to the body. |
| `mental_health` | Mental health | Salud mental | Saúde mental | Emotions, stress, therapy and well-being. |
| `fitness` | Fitness | Ejercicio | Exercício | Training the body for health. |

### Sports

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `sports` | Sports | Deportes | Esportes | Competitions, teams and athletes, and sport as a pastime. |
| `football` | Football | Fútbol | Futebol | Association football, which some countries call soccer. |
| `basketball` | Basketball | Baloncesto | Basquete | The NBA, European and national leagues. |
| `motorsport` | Motorsport | Deportes de motor | Esportes a motor | Formula 1, MotoGP, rallies and other races of cars and motorcycles. |
| `cycling` | Cycling | Ciclismo | Ciclismo | Races and riders, and bicycles as sport. |
| `running` | Running | Correr | Corrida | Running, from the first kilometres to the marathon. |
| `tennis` | Tennis | Tenis | Tênis | Tournaments and players of tennis and padel. |
| `outdoor_sports` | Mountain and water sports | Montaña y mar | Montanha e mar | Climbing, mountaineering, surfing, swimming and other sport in nature or water. |

### Games

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `games` | Games | Juegos | Jogos | Playing: video games, board games and role-playing. |
| `video_games` | Video games | Videojuegos | Videogames | Games for consoles, computers and phones, and the people who make them. |
| `board_games` | Board and role-playing games | Juegos de mesa y rol | Jogos de tabuleiro e RPG | Games around a table. |
| `chess` | Chess | Ajedrez | Xadrez | Tournaments, players and lessons of chess. |

### Film and TV

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `film_tv` | Film and TV | Cine y series | Cinema e séries | Films, series and those who make them. |
| `film` | Film | Cine | Cinema | Films: news, reviews and essays. |
| `tv_series` | Series | Series | Séries | Television and streaming series. |
| `anime` | Anime and manga | Anime y manga | Anime e mangá | Japanese animation and comics. |

### Music

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `music` | Music | Música | Música | Songs, records, concerts and musicians. |
| `pop_rock` | Pop, rock and hip-hop | Pop, rock y hip-hop | Pop, rock e hip-hop | Popular music and its scenes. |
| `electronic_music` | Electronic music | Música electrónica | Música eletrônica | DJs, clubs, and music made with machines. |
| `jazz` | Jazz | Jazz | Jazz | Jazz and improvised music. |
| `classical_music` | Classical music | Música clásica | Música clássica | Orchestras, opera and composers. |
| `music_making` | Making music | Hacer música | Fazer música | Instruments, studios, synthesizers and recording. |

### Books

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `books` | Books | Libros | Livros | Books, authors, reading and publishing. |
| `science_fiction` | Science fiction and fantasy | Ciencia ficción y fantasía | Ficção científica e fantasia | Books and stories of science fiction, fantasy and horror. |
| `crime_fiction` | Crime fiction | Novela negra | Romance policial | Mysteries, thrillers and true crime in books. |
| `poetry` | Poetry | Poesía | Poesia | Poems, poets and their readers. |
| `publishing` | Publishing | Mundo editorial | Mercado editorial | Publishers, bookshops, libraries and the trade of books. |

### Visual and stage arts

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `arts` | Visual and stage arts | Artes visuales y escénicas | Artes visuais e cênicas | Exhibitions, artists, photography, theatre and dance. |
| `visual_art` | Visual art | Artes visuales | Artes visuais | Painting, sculpture, new art, museums and galleries. |
| `photography` | Photography | Fotografía | Fotografia | Pictures, photographers, cameras and how to use them. |
| `stage` | Theatre and dance | Teatro y danza | Teatro e dança | Plays, musicals, dance and other work on a stage. |

### Culture and ideas

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `culture` | Culture and ideas | Cultura e ideas | Cultura e ideias | Essays, thought, language and culture across the arts. |
| `philosophy` | Philosophy | Filosofía | Filosofia | Philosophers, ethics and questions without a final answer. |
| `language` | Language | Lenguaje | Linguagem | Words, grammar, languages and how people speak. |

### History

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `history` | History | Historia | História | The past, from first humans to living memory. |
| `archaeology` | Archaeology | Arqueología | Arqueologia | Finds, digs and ancient remains. |

### Food and drink

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `food` | Food and drink | Comida y bebida | Comida e bebida | Cooking, eating out, drinks, and where food comes from. |
| `recipes` | Recipes | Recetas | Receitas | Dishes to cook at home. |
| `restaurants` | Restaurants | Restaurantes | Restaurantes | Chefs, places to eat and the trade. |
| `drinks` | Drinks | Bebidas | Bebidas | Coffee, wine, beer and cocktails. |

### Travel

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `travel` | Travel | Viajes | Viagens | Places to visit, how to get there, and stories from the road. |
| `travel_industry` | Travel industry | Sector turístico | Setor de turismo | Hotels, airlines, prices and tourism as a business. |
| `outdoors` | Hiking and adventure | Senderismo y aventura | Trilhas e aventura | Long walks, bicycle journeys and camping. |

### Home and making

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `home` | Home and making | Casa y manualidades | Casa e faça você mesmo | Making a home and making things: decoration, garden, pets, crafts and electronics. |
| `decoration` | Decoration | Decoración | Decoração | Rooms, furniture and living spaces. |
| `gardening` | Gardening | Jardinería | Jardinagem | Plants, gardens and growing vegetables. |
| `making` | Making and electronics | Inventos y electrónica | Faça você mesmo e eletrônica | Arduino, Raspberry Pi, 3D printing, repairs and other projects. |
| `crafts` | Crafts | Artesanía | Artesanato | Knitting, sewing, woodwork and other work by hand. |
| `pets` | Pets | Mascotas | Animais de estimação | Living with dogs, cats and other animals. |

### Style

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `style` | Style | Estilo | Estilo | Clothes, beauty, watches and taste. |
| `fashion` | Fashion | Moda | Moda | Clothes, designers, trends and the industry. |
| `beauty` | Beauty | Belleza | Beleza | Skin care, make-up and hair. |
| `watches` | Watches | Relojes | Relógios | Wristwatches and those who make them. |

### Family and education

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `family` | Family and education | Familia y educación | Família e educação | Raising children, and learning at any age. |
| `parenting` | Parenting | Crianza | Criação dos filhos | Pregnancy, children, teenagers and family life. |
| `education` | Education | Educación | Educação | Schools, universities, teaching and education policy. |

### Transport

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `transport` | Transport | Transporte | Transporte | How people and goods move. |
| `cars` | Cars | Automóviles | Carros | New and old cars, driving and the car industry. |
| `motorcycles` | Motorcycles | Motos | Motos | Motorcycles, riding and building them. |
| `aviation` | Aviation | Aviación | Aviação | Aircraft, airlines and airports. |
| `trains` | Trains | Trenes | Trens | Railways and metros. |
| `urban_mobility` | Getting around the city | Movilidad urbana | Mobilidade urbana | Buses, bicycles, walking and streets. |
| `shipping` | Ships | Barcos | Navios | Ships, ports and trade by sea. |

### Comics and humour

| ID | English | Spanish | Portuguese | Definition |
|---|---|---|---|---|
| `humour` | Comics and humour | Cómics y humor | Quadrinhos e humor | Things made to laugh, and comics of any kind. |
| `comics` | Comics | Cómics | Quadrinhos | Strips, graphic novels, superheroes, and news about them. |
| `satire` | Satire | Sátira | Sátira | Invented news and jokes about real life. |
