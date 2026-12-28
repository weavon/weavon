USE [shop]
GO
CREATE TABLE [dbo].[Order Details](
	[OrderID] [int] IDENTITY(1,1) NOT NULL,
	[Price] [money] NOT NULL CONSTRAINT [DF_Price] DEFAULT ((0)),
	[Total] AS ([Price]*(2)) PERSISTED,
 CONSTRAINT [PK_Order_Details] PRIMARY KEY CLUSTERED 
(
	[OrderID] ASC
)WITH (PAD_INDEX = OFF) ON [PRIMARY]
) ON [PRIMARY]
GO
CREATE NONCLUSTERED INDEX [Price] ON [dbo].[Order Details]([Price] ASC)
GO
CREATE VIEW [dbo].[Totals] AS SELECT [Total] FROM [dbo].[Order Details]
GO
