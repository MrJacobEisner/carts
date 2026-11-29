Unable to find image 'python:3.12-alpine' locally
3.12-alpine: Pulling from library/python
aa121b1b1cdb: Pulling fs layer
881fc932939e: Pulling fs layer
113b91713f05: Pulling fs layer
cc36311dc778: Pulling fs layer
cc36311dc778: Download complete
aa121b1b1cdb: Download complete
881fc932939e: Download complete
113b91713f05: Download complete
69d5cdcd015f: Download complete
bfa9e4cb3258: Download complete
aa121b1b1cdb: Pull complete
881fc932939e: Pull complete
cc36311dc778: Pull complete
113b91713f05: Pull complete
Digest: sha256:c5ba3deef00c7758561a0f03c26f44f10589263d40e732b8748e0d1f38f6dd89
Status: Downloaded newer image for python:3.12-alpine
| # | Request | Status (java-ref / rust / java-baseline) | Body vs java-ref |
|---|---|---|---|
| 1 | `GET /carts/x` | 200 / 200 / 200 | identical / identical |
| 2 | `GET /carts/x/items` | 200 / 200 / 200 | identical / identical |
| 3 | `GET /carts/zz-probe` | 200 / 200 / 200 | identical / identical |
| 4 | `GET /carts/zz-probe/items` | 200 / 200 / 200 | identical / identical |
| 5 | `GET /carts/zz-probe/items/abc` | 200 / 200 / 200 | identical / identical |
| 6 | `GET /carts/57a98d98e4b00679b4a830b2` | 200 / 200 / 200 | identical / identical |
| 7 | `GET /carts/57a98d98e4b00679b4a830b2/items` | 200 / 200 / 200 | identical / identical |
| 8 | `GET /carts/57a98d98e4b00679b4a830b2/items/3395a43e-2d88-40de-b95f-e00e1502085b` | 200 / 200 / 200 | identical / identical |
| 9 | `GET /carts/57a98d98e4b00679b4a830b2/items/510a0d7e-8e83-4193-b483-e27e09ddc34d` | 200 / 200 / 200 | identical / identical |
| 10 | `GET /carts/57a98d98e4b00679b4a830b2/items/808a2de1-1aaa-4c25-a9b9-6612e8f29a38` | 200 / 200 / 200 | identical / identical |
| 11 | `GET /carts/57a98d98e4b00679b4a830b2/items/03fef6ac-1896-4ce8-bd69-b798f85c6e0b` | 200 / 200 / 200 | identical / identical |
| 12 | `GET /carts/57a98d98e4b00679b4a830b2/items/819e1fbf-8b7e-4f6d-811f-693534916a8b` | 200 / 200 / 200 | identical / identical |
| 13 | `GET /carts/57a98d98e4b00679b4a830b2/items/a0a4f044-b040-410d-8ead-4de0446aec7e` | 200 / 200 / 200 | identical / identical |
| 14 | `GET /carts/57a98d98e4b00679b4a830b5` | 200 / 200 / 200 | identical / identical |
| 15 | `GET /carts/57a98d98e4b00679b4a830b5/items` | 200 / 200 / 200 | identical / identical |
| 16 | `GET /carts/57a98d98e4b00679b4a830b5/items/837ab141-399e-4c1f-9abc-bace40296bac` | 200 / 200 / 200 | identical / identical |
| 17 | `GET /carts/57a98d98e4b00679b4a830b5/items/a0a4f044-b040-410d-8ead-4de0446aec7e` | 200 / 200 / 200 | identical / identical |
| 18 | `GET /carts/G_vJ0fD3nGnlSVg4rdECCVwLrkIctKag` | 200 / 200 / 200 | identical / identical |
| 19 | `GET /carts/G_vJ0fD3nGnlSVg4rdECCVwLrkIctKag/items` | 200 / 200 / 200 | identical / identical |
| 20 | `GET /carts/G_vJ0fD3nGnlSVg4rdECCVwLrkIctKag/items/d3588630-ad8e-49df-bbd7-3167f7efb246` | 200 / 200 / 200 | identical / identical |
| 21 | `GET /carts/G_vJ0fD3nGnlSVg4rdECCVwLrkIctKag/items/zzz4f044-b040-410d-8ead-4de0446aec7e` | 200 / 200 / 200 | identical / identical |
| 22 | `GET /carts/uap10QSOG_Aesy4SFn-dP8C-Qdde2hQg` | 200 / 200 / 200 | identical / identical |
| 23 | `GET /carts/uap10QSOG_Aesy4SFn-dP8C-Qdde2hQg/items` | 200 / 200 / 200 | identical / identical |
| 24 | `GET /carts/orders-rs-ref` | 200 / 200 / 200 | identical / identical |
| 25 | `GET /carts/orders-rs-ref/items` | 200 / 200 / 200 | identical / identical |
| 26 | `GET /carts/orders-rs-ref/items/3395a43e-2d88-40de-b95f-e00e1502085b` | 200 / 200 / 200 | identical / identical |
| 27 | `GET /carts/orders-rs-ref/items/808a2de1-1aaa-4c25-a9b9-6612e8f29a38` | 200 / 200 / 200 | identical / identical |
| 28 | `GET /carts/orders-rs-decline` | 200 / 200 / 200 | identical / identical |
| 29 | `GET /carts/orders-rs-decline/items` | 200 / 200 / 200 | identical / identical |
| 30 | `GET /carts/orders-rs-decline/items/03fef6ac-1896-4ce8-bd69-b798f85c6e0b` | 200 / 200 / 200 | identical / identical |
| 31 | `GET /carts/orders-rs-decline/items/3395a43e-2d88-40de-b95f-e00e1502085b` | 200 / 200 / 200 | identical / identical |
| 32 | `GET /carts/lstKaPyBItiAq3D6XuWmkjeoWieV9K04` | 200 / 200 / 200 | identical / identical |
| 33 | `GET /carts/lstKaPyBItiAq3D6XuWmkjeoWieV9K04/items` | 200 / 200 / 200 | identical / identical |
| 34 | `GET /carts/YdsHoXWAmTIwZQJaI03bB7QytrfbmZ8k` | 200 / 200 / 200 | identical / identical |
| 35 | `GET /carts/YdsHoXWAmTIwZQJaI03bB7QytrfbmZ8k/items` | 200 / 200 / 200 | identical / identical |
| 36 | `GET /carts/iV2JYPmIHqh8Bh8o7R7L0uG--Aujhr3D` | 200 / 200 / 200 | identical / identical |
| 37 | `GET /carts/iV2JYPmIHqh8Bh8o7R7L0uG--Aujhr3D/items` | 200 / 200 / 200 | identical / identical |
| 38 | `GET /carts/kgS3eXQ0-FoxHIJPlQGy5Cza766n2X7C` | 200 / 200 / 200 | identical / identical |
| 39 | `GET /carts/kgS3eXQ0-FoxHIJPlQGy5Cza766n2X7C/items` | 200 / 200 / 200 | identical / identical |
| 40 | `GET /carts/NgHqqhZggrd_Rx3k7StbQSGyAPSLrnUZ` | 200 / 200 / 200 | identical / identical |
| 41 | `GET /carts/NgHqqhZggrd_Rx3k7StbQSGyAPSLrnUZ/items` | 200 / 200 / 200 | identical / identical |
| 42 | `GET /carts/ZWqQkEAahnLRIo8VaIZJWJe1hYkxFSme` | 200 / 200 / 200 | identical / identical |
| 43 | `GET /carts/ZWqQkEAahnLRIo8VaIZJWJe1hYkxFSme/items` | 200 / 200 / 200 | identical / identical |
| 44 | `GET /carts/62gF5pctY285AZpFgg6unveKdGdw0O3p` | 200 / 200 / 200 | identical / identical |
| 45 | `GET /carts/62gF5pctY285AZpFgg6unveKdGdw0O3p/items` | 200 / 200 / 200 | identical / identical |
| 46 | `GET /carts/IaBTjjombdCkfCvY8gDjnEvv1qFPbXPo` | 200 / 200 / 200 | identical / identical |
| 47 | `GET /carts/IaBTjjombdCkfCvY8gDjnEvv1qFPbXPo/items` | 200 / 200 / 200 | identical / identical |
| 48 | `GET /carts/ej2rzISrbmTfD_76AjvyPuJizhkg-gqy` | 200 / 200 / 200 | identical / identical |
| 49 | `GET /carts/ej2rzISrbmTfD_76AjvyPuJizhkg-gqy/items` | 200 / 200 / 200 | identical / identical |
| 50 | `GET /carts/a-pwBFyBpkmChqX1K6LOFGisxRPvXOHm` | 200 / 200 / 200 | identical / identical |
| 51 | `GET /carts/a-pwBFyBpkmChqX1K6LOFGisxRPvXOHm/items` | 200 / 200 / 200 | identical / identical |
| 52 | `GET /carts/oLh0sti3oGhYBfGr4P8Oni10_nX7OnyL` | 200 / 200 / 200 | identical / identical |
| 53 | `GET /carts/oLh0sti3oGhYBfGr4P8Oni10_nX7OnyL/items` | 200 / 200 / 200 | identical / identical |
| 54 | `GET /carts/dTs-uFWCDEx7nGYdn4oblUcnMSXzUvPj` | 200 / 200 / 200 | identical / identical |
| 55 | `GET /carts/dTs-uFWCDEx7nGYdn4oblUcnMSXzUvPj/items` | 200 / 200 / 200 | identical / identical |
| 56 | `GET /carts/kkt_x87Dnz-D4PuhICPd4jsWICwbSbUf` | 200 / 200 / 200 | identical / identical |
| 57 | `GET /carts/kkt_x87Dnz-D4PuhICPd4jsWICwbSbUf/items` | 200 / 200 / 200 | identical / identical |
| 58 | `GET /health` | 200 / 200 / 200 | identical / identical |

Requests: 58, differences: 0
